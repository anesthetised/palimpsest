//! Local encoders. A matching length alone does not make vectors comparable.
use crate::Error;
use serde::Serialize;

#[cfg(feature = "e5")]
mod e5;
#[cfg(feature = "e5")]
pub use e5::E5;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Space {
    pub provider: &'static str,
    pub revision: &'static str,
    pub preprocessing: &'static str,
    pub dimensions: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Query,
    Passage,
}

/// Implementations return unit vectors and keep the same space for their lifetime.
pub trait Embedder: Send {
    fn space(&self) -> Space;
    fn encode(&mut self, role: Role, text: &str) -> Result<Vec<f32>, Error>;
}

#[derive(Debug)]
pub struct Embedding {
    pub(crate) space: Space,
    pub(crate) values: Vec<f32>,
}

impl Embedding {
    pub(crate) fn encode(model: &mut dyn Embedder, role: Role, text: &str) -> Result<Self, Error> {
        Self::new(model.space(), model.encode(role, text)?)
    }

    pub(crate) fn new(space: Space, values: Vec<f32>) -> Result<Self, Error> {
        let norm: f32 = values.iter().map(|x| x * x).sum();
        if values.len() != space.dimensions || !norm.is_finite() || (norm - 1.).abs() > 0.001 {
            return Err(Error::Embedding("invalid embedding"));
        }
        Ok(Self { space, values })
    }

    pub fn space(&self) -> Space {
        self.space
    }

    pub fn similarity(&self, other: &Self) -> Result<f32, Error> {
        if self.space != other.space {
            return Err(Error::Embedding("incompatible vector spaces"));
        }
        Ok(self
            .values
            .iter()
            .zip(&other.values)
            .map(|(x, y)| x * y)
            .sum())
    }
}

/// Deterministic offline baseline without model artifacts.
pub struct Hashed;
pub const DIM: usize = 384;

impl Embedder for Hashed {
    fn space(&self) -> Space {
        Space {
            provider: "blake3",
            revision: "word-counts-v1",
            preprocessing: "whitespace/lowercase/u16le-mod/l2",
            dimensions: DIM,
        }
    }

    fn encode(&mut self, _: Role, text: &str) -> Result<Vec<f32>, Error> {
        let mut v = vec![0f32; DIM];
        for word in text.split_whitespace() {
            let hash = blake3::hash(word.to_lowercase().as_bytes());
            let bytes = hash.as_bytes();
            let index = u16::from_le_bytes([bytes[0], bytes[1]]) as usize % DIM;
            v[index] += 1.0;
        }
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1.0);
        for x in &mut v {
            *x /= norm;
        }
        Ok(v)
    }
}
