//! Translate a length-prefixed AVC sample into Annex B for OpenH264.
//! Adapted from the approach in Zeus's src/animation.rs, with explicit
//! length-width, expansion and allocation checks.

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum PacketError {
    InvalidLengthWidth,
    InvalidSample,
    SampleTooLarge,
    Allocation,
}

/// Reuses `out` between packets. On any error, `out` is empty so the decoder
/// cannot accidentally consume a valid prefix of a rejected access unit.
pub fn annex_b(
    input: &[u8],
    length_width: u8,
    max_bytes: usize,
    out: &mut Vec<u8>,
) -> Result<(), PacketError> {
    out.clear();
    // Three-byte lengths are reserved in an AVC configuration record.
    if !matches!(length_width, 1 | 2 | 4) {
        return Err(PacketError::InvalidLengthWidth);
    }
    let width = usize::from(length_width);
    if input.is_empty() {
        return Err(PacketError::InvalidSample);
    }
    if input.len() > max_bytes {
        return Err(PacketError::SampleTooLarge);
    }
    // Validate once before writing, then reserve just the bounded output.
    let mut size = 0usize;
    for_each_nal(input, width, |nal| {
        size = size
            .checked_add(4)
            .and_then(|size| size.checked_add(nal.len()))
            .filter(|size| *size <= max_bytes)
            .ok_or(PacketError::SampleTooLarge)?;
        Ok(())
    })?;
    out.try_reserve_exact(size)
        .map_err(|_| PacketError::Allocation)?;
    for_each_nal(input, width, |nal| {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(nal);
        Ok(())
    })
}

fn for_each_nal(
    mut input: &[u8],
    width: usize,
    mut visit: impl FnMut(&[u8]) -> Result<(), PacketError>,
) -> Result<(), PacketError> {
    while !input.is_empty() {
        let (prefix, rest) = input
            .split_at_checked(width)
            .ok_or(PacketError::InvalidSample)?;
        let len = prefix.iter().fold(0u32, |n, &b| (n << 8) | u32::from(b));
        let len = usize::try_from(len).map_err(|_| PacketError::SampleTooLarge)?;
        let (nal, next) = rest
            .split_at_checked(len)
            .ok_or(PacketError::InvalidSample)?;
        if nal.is_empty() {
            return Err(PacketError::InvalidSample);
        }
        visit(nal)?;
        input = next;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_all_valid_prefix_widths_and_reuses_output() {
        let expected = [0, 0, 0, 1, 0x65, 0x33, 0, 0, 0, 1, 0x06];
        let mut out = Vec::with_capacity(64);
        let capacity = out.capacity();
        for width in [1u8, 2, 4] {
            let mut packet = Vec::new();
            for nal in [&[0x65, 0x33][..], &[0x06][..]] {
                packet
                    .extend_from_slice(&(nal.len() as u32).to_be_bytes()[4 - usize::from(width)..]);
                packet.extend_from_slice(nal);
            }
            annex_b(&packet, width, expected.len(), &mut out).unwrap();
            assert_eq!(out, expected);
            assert_eq!(out.capacity(), capacity);
        }
    }

    #[test]
    fn refuses_invalid_samples_without_leaving_decodable_prefix() {
        let mut out = vec![7; 8];
        for (bytes, width, cap, error) in [
            (&[1, 0x65, 2, 0x06][..], 1, 32, PacketError::InvalidSample),
            (&[0][..], 1, 32, PacketError::InvalidSample),
            (&[1, 0x65][..], 1, 4, PacketError::SampleTooLarge),
            (&[0, 0, 1, 0x65][..], 3, 32, PacketError::InvalidLengthWidth),
        ] {
            assert_eq!(annex_b(bytes, width, cap, &mut out), Err(error));
            assert!(out.is_empty());
        }
    }
}
