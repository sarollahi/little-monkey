//! Little Monkey's correction of RUSTSEC-2026-0724, see `LITTLE_MONKEY_PATCH.md`.
//!
//! The D-Bus specification asks receivers to ignore flags and header fields that they don't know.
//! Decoding a header rejects both, and a connection ends at the first message that it can't
//! decode. So both are taken out of a message as it arrives, before anything decodes it, as
//! dbus-daemon does with such fields for its clients.

use zvariant::{Endian, Signature, serialized::Format};

use super::{Flags, header::MIN_MESSAGE_SIZE};
use crate::utils::{padding_for_8_bytes, padding_for_n_bytes};

/// Clear the flags in the primary header at the start of `bytes` that zbus doesn't know.
pub(crate) fn clear_flags(bytes: &mut [u8]) {
    bytes[FLAGS] &= enumflags2::BitFlags::<Flags>::all().bits();
}

/// Take the header fields that zbus doesn't know out of the whole message in `bytes`, whose header
/// ends at `header_len`, and return where it ends now.
///
/// A header that can't be followed to its end is left as it is, for the decoder to reject.
pub(crate) fn remove_fields(bytes: &mut Vec<u8>, header_len: usize, endian: Endian) -> usize {
    let Some(fields) = fields(&bytes[..header_len], endian) else {
        return header_len;
    };
    if fields.iter().all(|field| field.known) {
        return header_len;
    }

    // Each field starts on an 8-byte boundary, so one that moves to where another one started
    // keeps the padding inside it right.
    let mut end = MIN_MESSAGE_SIZE;
    for field in fields.iter().filter(|field| field.known) {
        let start = end + padding_for_8_bytes(end);
        bytes[end..start].fill(0);
        bytes.copy_within(field.start..field.end, start);
        end = start + (field.end - field.start);
    }

    // The body starts on an 8-byte boundary too.
    let body = end + padding_for_8_bytes(end);
    bytes[end..body].fill(0);
    bytes.drain(body..header_len + padding_for_8_bytes(header_len));

    let len = (end - MIN_MESSAGE_SIZE) as u32;
    bytes[MIN_MESSAGE_SIZE - 4..MIN_MESSAGE_SIZE].copy_from_slice(&match endian {
        Endian::Little => len.to_le_bytes(),
        Endian::Big => len.to_be_bytes(),
    });

    end
}

/// Where a header field lies in its message, without the padding around it.
struct Field {
    start: usize,
    end: usize,
    known: bool,
}

/// The fields of `header`, or `None` if it isn't well formed.
fn fields(header: &[u8], endian: Endian) -> Option<Vec<Field>> {
    let mut fields = vec![];
    let mut reader = Reader {
        bytes: header,
        pos: MIN_MESSAGE_SIZE,
        endian,
    };
    while reader.pos < header.len() {
        reader.align(8)?;
        let start = reader.pos;
        let code = reader.u8()?;
        // The variant is in the array of the fields, and in the structure of its field.
        reader.skip_variant(2)?;
        fields.push(Field {
            start,
            end: reader.pos,
            // 0 is not an unknown code but an invalid one. It stays, for the decoder to reject.
            known: code <= LAST_CODE,
        });
    }

    Some(fields)
}

/// Goes over values without decoding them: what an unknown field holds is nobody's business here,
/// so a value that zbus couldn't decode, such as a handle without its file descriptor, must not
/// end the connection either.
struct Reader<'b> {
    bytes: &'b [u8],
    pos: usize,
    endian: Endian,
}

impl<'b> Reader<'b> {
    fn take(&mut self, len: usize) -> Option<&'b [u8]> {
        let end = self.pos.checked_add(len)?;
        let taken = self.bytes.get(self.pos..end)?;
        self.pos = end;

        Some(taken)
    }

    fn align(&mut self, alignment: usize) -> Option<()> {
        self.take(padding_for_n_bytes(self.pos, alignment))
            .map(|_| ())
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    /// A length, which comes on a 4-byte boundary.
    fn len(&mut self) -> Option<usize> {
        self.align(4)?;
        let bytes = self.take(4)?.try_into().ok()?;

        Some(match self.endian {
            Endian::Little => u32::from_le_bytes(bytes),
            Endian::Big => u32::from_be_bytes(bytes),
        } as usize)
    }

    /// Skip a variant in `depth` containers: the signature of its value, then the value.
    fn skip_variant(&mut self, depth: u8) -> Option<()> {
        let len = self.u8()?;
        let signature = Signature::from_bytes(self.take(len.into())?).ok()?;
        if self.u8()? != 0 || len == 0 || signature.contains_maybe() {
            return None;
        }

        self.skip_value(&signature, depth + 1)
    }

    /// Skip a value of the type of `signature` in `depth` containers.
    fn skip_value(&mut self, signature: &Signature, depth: u8) -> Option<()> {
        // Also keeps the recursion bounded.
        if depth > MAX_DEPTH {
            return None;
        }

        match signature {
            // The length doesn't count the 0 at the end.
            Signature::Str | Signature::ObjectPath => {
                let len = self.len()?;
                self.take(len.checked_add(1)?)?;
            }
            Signature::Signature => {
                let len = self.u8()?;
                self.take(usize::from(len) + 1)?;
            }
            Signature::Variant => self.skip_variant(depth)?,
            // The length doesn't count the padding before the first element.
            Signature::Array(element) => {
                let len = self.len()?;
                self.align(element.alignment(Format::DBus))?;
                self.take(len)?;
            }
            Signature::Dict { .. } => {
                let len = self.len()?;
                self.align(8)?;
                self.take(len)?;
            }
            Signature::Structure(fields) => {
                self.align(8)?;
                for field in fields.iter() {
                    self.skip_value(field, depth + 1)?;
                }
            }
            // Every other type has a fixed size, which is its alignment.
            _ => {
                let size = signature.alignment(Format::DBus);
                self.align(size)?;
                self.take(size)?;
            }
        }

        Some(())
    }
}

/// Where the flags lie in a message.
const FLAGS: usize = 2;

/// The code of the last header field that zbus knows, the number of file descriptors.
const LAST_CODE: u8 = super::FieldCode::UnixFDs as u8;

/// How many containers a value can be in, at most: 32 arrays and 32 structures.
const MAX_DEPTH: u8 = 64;
