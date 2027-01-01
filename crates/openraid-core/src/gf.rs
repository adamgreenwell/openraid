//! GF(2^8) arithmetic for the OpenRAID parity code.
//!
//! The field uses the primitive polynomial x^8 + x^4 + x^3 + x^2 + 1
//! (`0x11d`). The element `0x02` is the generator used for Q coefficients.

/// Primitive polynomial bits below x^8.
pub const GF_POLY: u16 = 0x11d;

/// Multiply two field elements.
pub const fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut product = 0u8;
    let mut bit = 0u8;
    while bit < 8 {
        if b & 1 != 0 {
            product ^= a;
        }
        let high = a & 0x80 != 0;
        a <<= 1;
        if high {
            a ^= 0x1d;
        }
        b >>= 1;
        bit += 1;
    }
    product
}

/// Raise a field element to an integer exponent.
pub fn gf_pow(mut base: u8, mut exponent: u16) -> u8 {
    let mut result = 1u8;
    while exponent != 0 {
        if exponent & 1 != 0 {
            result = gf_mul(result, base);
        }
        base = gf_mul(base, base);
        exponent >>= 1;
    }
    result
}

/// Multiplicative inverse, or `None` for zero.
pub fn gf_inv(value: u8) -> Option<u8> {
    if value == 0 {
        None
    } else {
        Some(gf_pow(value, 254))
    }
}
