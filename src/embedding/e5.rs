use super::{Embedder, Role, Space};
use crate::Error;
use ort::{session::Session, value::Tensor};
use sha2::{Digest, Sha256};
use std::path::Path;
use tokenizers::{Tokenizer, TruncationParams};

const MODEL: &str = "ca456c06b3a9505ddfd9131408916dd79290368331e7d76bb621f1cba6bc8665";
const TOKENIZER: &str = "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39";
const WIDTH: usize = 384;

pub struct E5 {
    session: Session,
    tokenizer: Tokenizer,
}

fn verified(path: &Path, digest: &str) -> Result<Vec<u8>, Error> {
    let bytes = std::fs::read(path).map_err(Error::Io)?;
    if format!("{:x}", Sha256::digest(&bytes)) != digest {
        return Err(Error::Embedding("unexpected E5 artifact checksum"));
    }
    Ok(bytes)
}

impl E5 {
    /// Load the pinned graph and tokenizer from verified bytes. The runtime
    /// path points to a trusted native library supplied by the operator.
    pub fn load(model: &Path, tokenizer: &Path, runtime: &Path) -> Result<Self, Error> {
        let mut tokenizer = Tokenizer::from_bytes(verified(tokenizer, TOKENIZER)?)
            .map_err(|_| Error::Embedding("invalid tokenizer"))?;
        tokenizer.with_padding(None);
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: 512,
                ..Default::default()
            }))
            .map_err(|_| Error::Embedding("invalid tokenizer truncation"))?;
        let bytes = verified(model, MODEL)?;
        ort::init_from(runtime.canonicalize().map_err(Error::Io)?)
            .map_err(|_| Error::Embedding("cannot load ONNX Runtime"))?
            .commit();
        let session = Session::builder()
            .map_err(|_| Error::Embedding("cannot initialize ONNX Runtime"))?
            .with_intra_threads(2)
            .map_err(|_| Error::Embedding("cannot configure ONNX Runtime"))?
            .commit_from_memory(&bytes)
            .map_err(|_| Error::Embedding("invalid ONNX graph"))?;
        Ok(Self { session, tokenizer })
    }
}

impl Embedder for E5 {
    fn space(&self) -> Space {
        Space {
            provider: "onnx/intfloat/multilingual-e5-small",
            revision: "614241f622f53c4eeff9890bdc4f31cfecc418b3",
            preprocessing: "query-passage/512/masked-mean/l2/v1",
            dimensions: WIDTH,
        }
    }

    fn encode(&mut self, role: Role, text: &str) -> Result<Vec<f32>, Error> {
        let prefix = match role {
            Role::Query => "query: ",
            Role::Passage => "passage: ",
        };
        let encoded = self
            .tokenizer
            .encode(format!("{prefix}{text}"), true)
            .map_err(|_| Error::Embedding("tokenization failed"))?;
        let len = encoded.len();
        let tensor = |xs: &[u32]| {
            let values: Vec<_> = xs.iter().copied().map(i64::from).collect();
            Tensor::from_array(([1, len], values))
                .map_err(|_| Error::Embedding("invalid model input"))
        };
        let outputs = self
            .session
            .run(ort::inputs![
                "input_ids" => tensor(encoded.get_ids())?,
                "attention_mask" => tensor(encoded.get_attention_mask())?,
                "token_type_ids" => tensor(encoded.get_type_ids())?,
            ])
            .map_err(|_| Error::Embedding("E5 inference failed"))?;
        let (shape, hidden) = outputs
            .get("last_hidden_state")
            .and_then(|v| v.try_extract_tensor::<f32>().ok())
            .ok_or(Error::Embedding("missing E5 output"))?;
        pool(shape, hidden, encoded.get_attention_mask())
    }
}

fn pool(shape: &[i64], hidden: &[f32], mask: &[u32]) -> Result<Vec<f32>, Error> {
    if shape != [1, mask.len() as i64, WIDTH as i64] {
        return Err(Error::Embedding("unexpected E5 output shape"));
    }
    // L2 normalization cancels the mean's positive denominator.
    let mut pooled = vec![0f32; WIDTH];
    for (row, &active) in hidden.as_chunks::<WIDTH>().0.iter().zip(mask) {
        if active != 0 {
            for (value, x) in pooled.iter_mut().zip(row) {
                *value += x;
            }
        }
    }
    let norm = pooled.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !norm.is_finite() || norm == 0.0 {
        return Err(Error::Embedding("invalid E5 output"));
    }
    for x in &mut pooled {
        *x /= norm;
    }
    Ok(pooled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pooling_normalizes_the_sum_of_unmasked_tokens() {
        let mut rows = [[0.0; WIDTH]; 3];
        rows[0][0] = 3.0;
        rows[1].fill(f32::NAN);
        rows[2][WIDTH - 1] = -4.0;

        let pooled = pool(&[1, 3, WIDTH as i64], rows.as_flattened(), &[1, 0, 1]).unwrap();
        let mut expected = [0.0; WIDTH];
        expected[0] = 0.6;
        expected[WIDTH - 1] = -0.8;
        assert_eq!(pooled, expected);
    }

    #[test]
    fn pooling_rejects_unexpected_batch_length_or_width() {
        for shape in [[2, 1, WIDTH as i64], [1, 2, WIDTH as i64], [1, 1, 1]] {
            assert!(matches!(
                pool(&shape, &[1.0; WIDTH], &[1]),
                Err(Error::Embedding("unexpected E5 output shape"))
            ));
        }
    }

    #[test]
    fn pooling_rejects_cancelling_or_fully_masked_tokens() {
        let rows = [[1.0; WIDTH], [-1.0; WIDTH], [2.0; WIDTH]];
        for mask in [[1, 1, 0], [0, 0, 0]] {
            assert!(matches!(
                pool(&[1, 3, WIDTH as i64], rows.as_flattened(), &mask),
                Err(Error::Embedding("invalid E5 output"))
            ));
        }
    }

    #[test]
    fn pooling_rejects_nonfinite_norms() {
        for value in [f32::NAN, f32::INFINITY, f32::MAX] {
            assert!(matches!(
                pool(&[1, 1, WIDTH as i64], &[value; WIDTH], &[1]),
                Err(Error::Embedding("invalid E5 output"))
            ));
        }
    }
}
