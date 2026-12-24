//! One signed root authenticates a distribution. Each recipient gets only its part.
use crate::{
    Bytes, Hash,
    crypto::{hash, sha},
};
use anyhow::{Result, ensure};
use minicbor::{Decode, Encode};
use rs_merkle::{Hasher, MerkleProof, MerkleTree};

#[derive(Clone)]
struct Node;

impl Hasher for Node {
    type Hash = [u8; 64];
    fn hash(data: &[u8]) -> Self::Hash {
        *sha(data)
    }
}

#[derive(Clone, Debug, Encode, Decode, PartialEq, Eq)]
pub struct Commitment {
    #[n(0)]
    pub count: u64,
    #[n(1)]
    pub root: Hash,
}

#[derive(Clone, Debug, Encode, Decode, PartialEq, Eq)]
pub struct Part<T> {
    #[n(0)]
    pub index: u64,
    #[n(1)]
    pub value: T,
    #[n(2)]
    pub proof: Bytes,
}

fn leaf<T: Encode<()>>(index: u64, value: &T) -> [u8; 64] {
    // Distinct from a 128-byte pair of inner node hashes.
    let digest = hash("bundle-value", value);
    *hash("bundle-leaf", (index, digest))
}

impl<T: Encode<()>> Part<T> {
    pub fn verify(&self, tree: &Commitment) -> Result<()> {
        ensure!(
            self.index < tree.count && tree.count <= i64::MAX as u64,
            "invalid distribution index"
        );
        let n = usize::try_from(tree.count)?;
        let mut index = self.index as usize;
        let mut size = n;
        let mut depth = 0;
        while size > 1 {
            if index ^ 1 < size {
                depth += 1;
            }
            index /= 2;
            size = size.div_ceil(2);
        }
        ensure!(self.proof.len() == depth * 64, "invalid proof length");
        let proof = MerkleProof::<Node>::try_from(self.proof.as_slice())
            .map_err(|_| anyhow::anyhow!("invalid inclusion proof"))?;
        ensure!(
            proof.verify(
                *tree.root,
                &[self.index as usize],
                &[leaf(self.index, &self.value)],
                n
            ),
            "invalid distribution proof"
        );
        Ok(())
    }
}

pub fn distribute<T: Encode<()>>(values: Vec<T>) -> Result<(Commitment, Vec<Part<T>>)> {
    ensure!(!values.is_empty(), "missing distribution");
    let leaves: Vec<_> = values
        .iter()
        .enumerate()
        .map(|(i, v)| leaf(i as u64, v))
        .collect();
    let tree = MerkleTree::<Node>::from_leaves(&leaves);
    let commitment = Commitment {
        count: values.len() as u64,
        root: tree.root().unwrap().into(),
    };
    let parts = values
        .into_iter()
        .enumerate()
        .map(|(i, value)| Part {
            index: i as u64,
            value,
            proof: tree.proof(&[i]).to_bytes().into(),
        })
        .collect();
    Ok((commitment, parts))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn odd_even_and_large_trees() -> Result<()> {
        for size in [1, 2, 3, 5, 8, 9, 3999] {
            let (root, mut parts) = distribute((0..size).collect::<Vec<u32>>())?;
            for part in &parts {
                part.verify(&root)?;
            }
            parts[0].value += 1;
            assert!(parts[0].verify(&root).is_err());
            parts[0].proof.push(0);
            assert!(parts[0].verify(&root).is_err());
        }
        Ok(())
    }
}
