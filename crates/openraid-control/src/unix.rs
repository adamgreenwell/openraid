//! Unix-domain-socket transport with peer UID authentication.

use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use crate::ControlService;
use crate::transport::{ClientTransport, ServeOutcome, TransportError, read_frame, write_frame};

/// Create (if missing) or validate a private socket directory.
///
/// The directory must be a real directory owned by the current effective user
/// with no group or other permission bits. A missing directory is created with
/// mode 0700. A daemon or test server should call this (or
/// [`UnixServer::bind_private`]) before exposing a control socket.
pub fn ensure_private_socket_directory(directory: &Path) -> io::Result<()> {
    let allowed_uid = unsafe { libc::geteuid() };
    match std::fs::symlink_metadata(directory) {
        Ok(_) => validate_private_socket_directory(directory, allowed_uid),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut builder = std::fs::DirBuilder::new();
            builder.mode(0o700);
            builder.create(directory)?;
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))?;
            validate_private_socket_directory(directory, allowed_uid)
        }
        Err(error) => Err(error),
    }
}

fn validate_private_socket_directory(directory: &Path, allowed_uid: u32) -> io::Result<()> {
    let metadata = std::fs::symlink_metadata(directory)?;
    if !metadata.file_type().is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket directory must be a real directory",
        ));
    }
    if metadata.uid() != allowed_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "socket directory must be owned by the service user",
        ));
    }
    if metadata.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "socket directory must not be accessible by group or others",
        ));
    }
    Ok(())
}

/// Unix-domain socket listener restricted to a single UID.
#[derive(Debug)]
pub struct UnixServer {
    listener: UnixListener,
    path: PathBuf,
    allowed_uid: u32,
}

impl UnixServer {
    /// Bind a socket in a private (0700) directory owned by the current user.
    ///
    /// Creates the parent directory if it does not exist. Refuses a symlink, a
    /// non-directory, a directory owned by another user, or a directory that is
    /// accessible by group or others. Prefer this over [`UnixServer::bind`] for
    /// a real service.
    pub fn bind_private(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let directory = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        ensure_private_socket_directory(directory)?;
        Self::bind(path)
    }

    /// Bind a new socket at `path`, replacing an existing socket file if one
    /// is present. Refuses to replace a regular file, directory, or symlink.
    /// The socket is set to mode 0600.
    pub fn bind(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Ok(metadata) = std::fs::symlink_metadata(&path) {
            if metadata.file_type().is_socket() {
                std::fs::remove_file(&path)?;
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "refusing to replace a non-socket path",
                ));
            }
        }
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        let allowed_uid = unsafe { libc::geteuid() };
        Ok(Self {
            listener,
            path,
            allowed_uid,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn allowed_uid(&self) -> u32 {
        self.allowed_uid
    }

    /// Override the allowed peer UID (for example in tests). Production
    /// daemons should normally leave this at the current effective UID.
    pub fn set_allowed_uid(&mut self, uid: u32) {
        self.allowed_uid = uid;
    }

    /// Accept one connection, authenticate the peer's UID, and serve framed
    /// JSON requests until the client disconnects. Requests are handled
    /// sequentially on this thread.
    pub fn serve_one(&mut self, service: &mut ControlService) -> io::Result<ServeOutcome> {
        let (mut stream, _address) = self.listener.accept()?;
        let peer_uid = peer_uid(&stream)?;
        if peer_uid != self.allowed_uid {
            let _ = stream.shutdown(std::net::Shutdown::Both);
            return Ok(ServeOutcome::PeerRejected);
        }
        loop {
            match read_frame(&mut stream) {
                Ok(None) => return Ok(ServeOutcome::Served),
                Ok(Some(request)) => {
                    let response = service.handle_json(&request);
                    write_frame(&mut stream, &response).map_err(|error| match error {
                        TransportError::Io(error) => error,
                        TransportError::Protocol(message)
                        | TransportError::Unavailable(message) => {
                            io::Error::new(io::ErrorKind::InvalidData, message)
                        }
                    })?;
                }
                Err(TransportError::Io(error)) => return Err(error),
                Err(TransportError::Protocol(_) | TransportError::Unavailable(_)) => {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    return Ok(ServeOutcome::Served);
                }
            }
        }
    }
}

impl Drop for UnixServer {
    fn drop(&mut self) {
        if let Ok(metadata) = std::fs::symlink_metadata(&self.path)
            && metadata.file_type().is_socket()
        {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Unix-domain socket client.
#[derive(Debug)]
pub struct UnixClient {
    stream: UnixStream,
}

impl UnixClient {
    /// Connect to a control socket after verifying it is a socket owned by the
    /// current effective user with no group or other permission bits.
    ///
    /// The peer-UID check in [`UnixServer::serve_one`] authenticates the client
    /// to the server; this check protects the client from a socket that another
    /// local user placed at the path in a shared directory. A socket created by
    /// the same user is within the same trust domain.
    pub fn connect(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let metadata = std::fs::symlink_metadata(path)?;
        if !metadata.file_type().is_socket() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "control endpoint must be a socket",
            ));
        }
        let allowed_uid = unsafe { libc::geteuid() };
        if metadata.uid() != allowed_uid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "control endpoint must be owned by the current user",
            ));
        }
        if metadata.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "control endpoint must not be accessible by group or others",
            ));
        }
        let stream = UnixStream::connect(path)?;
        Ok(Self { stream })
    }
}

impl ClientTransport for UnixClient {
    fn exchange(&mut self, request_json: &str) -> Result<String, TransportError> {
        write_frame(&mut self.stream, request_json)?;
        match read_frame(&mut self.stream)? {
            Some(response) => Ok(response),
            None => Err(TransportError::Protocol(
                "server closed the connection before responding".to_string(),
            )),
        }
    }
}

#[cfg(target_os = "linux")]
fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    if result == 0 {
        Ok(credentials.uid)
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "macos")]
fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    if result == 0 {
        Ok(uid)
    } else {
        Err(io::Error::last_os_error())
    }
}
