//! Windows named-pipe transport with peer-user authentication.

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{FromRawHandle, RawHandle};
use std::ptr;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::ControlService;
use crate::transport::{ClientTransport, ServeOutcome, TransportError, read_frame, write_frame};

fn validate_pipe_name(name: &str) -> io::Result<()> {
    if name.is_empty() || name.contains('\\') || name.contains('/') {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "named pipe name must be non-empty and contain no path separators",
        ))
    } else {
        Ok(())
    }
}

fn pipe_path(name: &str) -> String {
    format!(r"\\.\pipe\{name}")
}

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn token_user_sid(token: HANDLE) -> io::Result<Vec<u8>> {
    let mut needed: u32 = 0;
    unsafe {
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0u8; needed as usize];
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

fn process_user_sid(process: HANDLE) -> io::Result<Vec<u8>> {
    let mut token: HANDLE = ptr::null_mut();
    let ok = unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let result = token_user_sid(token);
    unsafe {
        CloseHandle(token);
    }
    result
}

fn sid_from_buffer(buffer: &[u8]) -> PSID {
    unsafe { (*(buffer.as_ptr() as *const TOKEN_USER)).User.Sid }
}

/// Owned security descriptor returned by the SDDL parser; freed on drop.
struct OwnedSecurityDescriptor(PSECURITY_DESCRIPTOR);

impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0 as HLOCAL);
            }
        }
    }
}

fn current_user_sid_string() -> io::Result<String> {
    let sid_buffer = process_user_sid(unsafe { GetCurrentProcess() })?;
    let mut text: *mut u16 = ptr::null_mut();
    let ok = unsafe { ConvertSidToStringSidW(sid_from_buffer(&sid_buffer), &mut text) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut length = 0usize;
    unsafe {
        while *text.add(length) != 0 {
            length += 1;
        }
    }
    let result = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) });
    unsafe {
        LocalFree(text as HLOCAL);
    }
    Ok(result)
}

/// Build a DACL that grants full access only to the current user SID.
///
/// The pipe is created with an explicit protected DACL instead of the default
/// descriptor so that other local users cannot even open a connection. The
/// peer-token check in `peer_is_same_user` remains as defense in depth.
fn private_pipe_security() -> io::Result<(SECURITY_ATTRIBUTES, OwnedSecurityDescriptor)> {
    let sid = current_user_sid_string()?;
    let sddl = format!("D:P(A;;GA;;;{sid})");
    let wide_sddl = wide(&sddl);
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide_sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let owned = OwnedSecurityDescriptor(descriptor);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: owned.0,
        bInheritHandle: 0,
    };
    Ok((attributes, owned))
}

fn peer_is_same_user(pipe: HANDLE) -> io::Result<bool> {
    let mut client_pid: u32 = 0;
    let ok = unsafe { GetNamedPipeClientProcessId(pipe, &mut client_pid) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, client_pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    let client_sid = process_user_sid(process);
    unsafe {
        CloseHandle(process);
    }
    let client_sid = client_sid?;
    let server_sid = process_user_sid(unsafe { GetCurrentProcess() })?;
    Ok(unsafe { EqualSid(sid_from_buffer(&client_sid), sid_from_buffer(&server_sid)) } != 0)
}

/// Windows named-pipe server restricted to the server user's SID.
#[derive(Debug, Clone)]
pub struct WindowsServer {
    pipe_name: String,
}

impl WindowsServer {
    pub fn new(name: impl Into<String>) -> io::Result<Self> {
        let pipe_name = name.into();
        validate_pipe_name(&pipe_name)?;
        Ok(Self { pipe_name })
    }

    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }

    pub fn pipe_path(&self) -> String {
        pipe_path(&self.pipe_name)
    }

    /// Create one pipe instance, wait for a client, authenticate its process
    /// token user against the server user's SID, and serve framed JSON until
    /// the client disconnects. Remote clients are rejected at the pipe layer.
    pub fn serve_one(&mut self, service: &mut ControlService) -> io::Result<ServeOutcome> {
        let path = wide(&self.pipe_path());
        let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        let (attributes, descriptor) = private_pipe_security()?;
        let handle = unsafe {
            CreateNamedPipeW(
                path.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                mode,
                1,
                64 * 1024,
                64 * 1024,
                0,
                &attributes,
            )
        };
        drop(descriptor);
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let connected = unsafe { ConnectNamedPipe(handle, ptr::null_mut()) };
        if connected == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32) {
                unsafe {
                    CloseHandle(handle);
                }
                return Err(error);
            }
        }
        match peer_is_same_user(handle) {
            Ok(true) => {}
            Ok(false) => {
                unsafe {
                    CloseHandle(handle);
                }
                return Ok(ServeOutcome::PeerRejected);
            }
            Err(error) => {
                unsafe {
                    CloseHandle(handle);
                }
                return Err(error);
            }
        }
        let mut file = unsafe { File::from_raw_handle(handle as RawHandle) };
        loop {
            match read_frame(&mut file) {
                Ok(None) => return Ok(ServeOutcome::Served),
                Ok(Some(request)) => {
                    let response = service.handle_json(&request);
                    write_frame(&mut file, &response).map_err(|error| match error {
                        TransportError::Io(error) => error,
                        TransportError::Protocol(message)
                        | TransportError::Unavailable(message) => {
                            io::Error::new(io::ErrorKind::InvalidData, message)
                        }
                    })?;
                }
                Err(TransportError::Io(error)) => return Err(error),
                Err(TransportError::Protocol(_) | TransportError::Unavailable(_)) => {
                    return Ok(ServeOutcome::Served);
                }
            }
        }
    }
}

/// Windows named-pipe client.
#[derive(Debug)]
pub struct WindowsClient {
    file: File,
}

impl WindowsClient {
    pub fn connect(name: &str) -> io::Result<Self> {
        validate_pipe_name(name)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(pipe_path(name))?;
        Ok(Self { file })
    }
}

impl ClientTransport for WindowsClient {
    fn exchange(&mut self, request_json: &str) -> Result<String, TransportError> {
        write_frame(&mut self.file, request_json)?;
        match read_frame(&mut self.file)? {
            Some(response) => Ok(response),
            None => Err(TransportError::Protocol(
                "server closed the pipe before responding".to_string(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_pipe_security_restricts_to_current_user_sid() {
        let sid = current_user_sid_string().expect("current user SID");
        assert!(sid.starts_with("S-1-"), "unexpected SID: {sid}");
        let (attributes, descriptor) = private_pipe_security().expect("pipe security");
        assert_eq!(attributes.nLength, size_of::<SECURITY_ATTRIBUTES>() as u32);
        assert!(!attributes.lpSecurityDescriptor.is_null());
        assert!(!descriptor.0.is_null());
    }
}
