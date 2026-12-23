//! Printing: what an `ecall` does when `a7` holds one of the print numbers.
//! They are the numbers RARS uses. With any other number in `a7`, also the
//! 0 it starts with, an `ecall` ends the program.

use crate::limits::{MAX_PRINTED_BYTES, MAX_PRINTED_TEXT_BYTES};

pub const PRINT_INT: u64 = 1;
pub const PRINT_TEXT: u64 = 4;
pub const PRINT_CHAR: u64 = 11;
pub const PRINT_HEX: u64 = 34;
pub const PRINT_UNSIGNED: u64 = 36;
/// What RARS calls "exit". Any number that prints nothing works as well.
pub const EXIT: u64 = 10;

/// Does an `ecall` with this number in `a7` print?
pub fn prints(a7: u64) -> bool {
    matches!(a7, PRINT_INT | PRINT_TEXT | PRINT_CHAR | PRINT_HEX | PRINT_UNSIGNED)
}

/// What one `ecall` prints. `a0` is the register as unsigned, `signed` the
/// same register as signed, and `byte` reads memory (`None` when the address
/// is outside it). `printed` is how much there is already.
pub(crate) fn output(
    a7: u64,
    a0: u64,
    signed: i64,
    printed: usize,
    byte: impl Fn(u64) -> Option<u8>,
) -> Result<Vec<u8>, String> {
    let text = match a7 {
        PRINT_INT => signed.to_string().into_bytes(),
        PRINT_HEX => format!("{a0:x}").into_bytes(),
        PRINT_UNSIGNED => a0.to_string().into_bytes(),
        PRINT_CHAR => vec![a0 as u8],
        _ => {
            let mut text = Vec::new();
            loop {
                let at = a0.wrapping_add(text.len() as u64);
                match byte(at) {
                    None => return Err(format!("ecall prints the text at an address, but there is no memory at 0x{at:08x}")),
                    Some(0) => break text,
                    Some(_) if text.len() + 1 == MAX_PRINTED_TEXT_BYTES => {
                        return Err(format!(
                            "the text at 0x{a0:08x} has no zero byte at its end: ecall looked through {MAX_PRINTED_TEXT_BYTES} bytes"
                        ))
                    }
                    Some(b) => text.push(b),
                }
            }
        }
    };
    if printed + text.len() > MAX_PRINTED_BYTES {
        return Err(format!("the program printed more than {} KB, so it was stopped", MAX_PRINTED_BYTES / 1024));
    }
    Ok(text)
}
