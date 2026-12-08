use thiserror::Error;

/// Storage format identifier for encoded embedding vectors.
pub const VECTOR_FORMAT: &str = "f32le";

/// Errors produced when decoding an embedding vector BLOB.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CodecError {
    #[error("embedding vector dimensions must be greater than zero")]
    ZeroDimensions,

    #[error(
        "vector BLOB length is {bytes} bytes, expected {} bytes for {dims} dimensions",
        dims.saturating_mul(4)
    )]
    LengthMismatch { bytes: usize, dims: usize },

    #[error("decoded vector contains non-finite value at index {index}")]
    NonFinite { index: usize },
}

/// Encodes an `f32` slice as tightly packed little-endian bytes (4 bytes per dimension).
pub fn encode_f32le(vector: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vector.len() * 4);
    for &value in vector {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// Decodes tightly packed little-endian `f32` bytes and validates dimension count and finiteness.
pub fn decode_f32le(bytes: &[u8], expected_dims: usize) -> Result<Vec<f32>, CodecError> {
    if expected_dims == 0 {
        return Err(CodecError::ZeroDimensions);
    }
    if expected_dims.checked_mul(4) != Some(bytes.len()) {
        return Err(CodecError::LengthMismatch {
            bytes: bytes.len(),
            dims: expected_dims,
        });
    }

    let mut out = Vec::with_capacity(expected_dims);
    let (chunks, _) = bytes.as_chunks::<4>();
    for (index, &chunk) in chunks.iter().enumerate() {
        let value = f32::from_le_bytes(chunk);
        if !value.is_finite() {
            return Err(CodecError::NonFinite { index });
        }
        out.push(value);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{CodecError, VECTOR_FORMAT, decode_f32le, encode_f32le};

    #[test]
    fn vector_format_is_f32le() {
        assert_eq!(VECTOR_FORMAT, "f32le");
    }

    #[test]
    fn exact_bytes_match_little_endian_f32() {
        let encoded = encode_f32le(&[1.0, -2.5]);
        assert_eq!(encoded, vec![0, 0, 128, 63, 0, 0, 32, 192]);
        let decoded = decode_f32le(&encoded, 2).expect("decode");
        assert_eq!(decoded, vec![1.0, -2.5]);
    }

    #[test]
    fn decode_rejects_zero_dimensions() {
        assert_eq!(decode_f32le(&[], 0), Err(CodecError::ZeroDimensions));
        assert_eq!(
            decode_f32le(&[0, 0, 0, 0], 0),
            Err(CodecError::ZeroDimensions)
        );
    }

    #[test]
    fn decode_rejects_length_mismatch() {
        assert_eq!(
            decode_f32le(&[0, 0, 0], 1),
            Err(CodecError::LengthMismatch { bytes: 3, dims: 1 })
        );
        assert_eq!(
            decode_f32le(&[0, 0, 0, 0], 2),
            Err(CodecError::LengthMismatch { bytes: 4, dims: 2 })
        );
        assert_eq!(
            decode_f32le(&[0, 0, 0, 0], usize::MAX),
            Err(CodecError::LengthMismatch {
                bytes: 4,
                dims: usize::MAX
            })
        );
    }

    #[test]
    fn decode_rejects_non_finite_values() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let bytes = encode_f32le(&[1.0, bad]);
            assert_eq!(
                decode_f32le(&bytes, 2),
                Err(CodecError::NonFinite { index: 1 })
            );
        }
    }

    proptest! {
        #[test]
        fn roundtrip_finite_vectors(
            values in prop::collection::vec(
                prop::num::f32::NORMAL | prop::num::f32::SUBNORMAL | prop::num::f32::ZERO,
                1..256
            )
        ) {
            let encoded = encode_f32le(&values);
            prop_assert_eq!(encoded.len(), values.len() * 4);
            let decoded = decode_f32le(&encoded, values.len()).expect("valid finite vector");
            prop_assert_eq!(decoded.len(), values.len());
            for (got, expected) in decoded.iter().zip(values.iter()) {
                prop_assert_eq!(got.to_bits(), expected.to_bits());
            }
        }
    }
}
