// SPDX-License-Identifier: Apache-2.0
use sha2::{Digest, Sha256};

type Hash = [u8; 32];

fn leaf(h: &Hash) -> Hash {
    Sha256::new()
        .chain_update([0])
        .chain_update(h)
        .finalize()
        .into()
}

fn node(left: &Hash, right: &Hash) -> Hash {
    Sha256::new()
        .chain_update([1])
        .chain_update(left)
        .chain_update(right)
        .finalize()
        .into()
}

fn split(n: usize) -> usize {
    1 << (usize::BITS - 1 - (n - 1).leading_zeros())
}

pub fn root(leaves: &[Hash]) -> Hash {
    match leaves {
        [] => Sha256::digest([]).into(),
        [one] => leaf(one),
        _ => {
            let k = split(leaves.len());
            node(&root(&leaves[..k]), &root(&leaves[k..]))
        }
    }
}

pub fn path(index: usize, leaves: &[Hash]) -> Vec<Hash> {
    if leaves.len() < 2 {
        return Vec::new();
    }
    let k = split(leaves.len());
    let (mut p, sibling) = if index < k {
        (path(index, &leaves[..k]), root(&leaves[k..]))
    } else {
        (path(index - k, &leaves[k..]), root(&leaves[..k]))
    };
    p.push(sibling);
    p
}

// RFC 9162 2.1.3.2, giving the root the path leads to, or None when it fits no tree of that size.
pub fn root_from_path<'a>(
    index: u64,
    size: u64,
    hash: &Hash,
    path: impl IntoIterator<Item = &'a Hash>,
) -> Option<Hash> {
    if index >= size {
        return None;
    }
    let (mut f, mut s) = (index, size - 1);
    let mut r = leaf(hash);
    for p in path {
        if s == 0 {
            return None;
        }
        if f & 1 == 1 || f == s {
            r = node(p, &r);
            while f & 1 == 0 && f != 0 {
                f >>= 1;
                s >>= 1;
            }
        } else {
            r = node(&r, p);
        }
        f >>= 1;
        s >>= 1;
    }
    (s == 0).then_some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_path_of_every_tree_up_to_33_leads_to_its_root_and_no_other() {
        let hashes: Vec<Hash> = (0u8..33).map(|i| Sha256::digest([i]).into()).collect();
        for n in 1..=hashes.len() {
            let leaves = &hashes[..n];
            let top = root(leaves);
            for (i, h) in leaves.iter().enumerate() {
                let p = path(i, leaves);
                let (i, size) = (i as u64, n as u64);
                assert_eq!(root_from_path(i, size, h, &p), Some(top));
                if n > 1 {
                    assert_ne!(root_from_path((i + 1) % size, size, h, &p), Some(top));
                }
                assert_eq!(root_from_path(size, size, h, &p), None);
            }
        }
    }

    #[test]
    fn a_two_leaf_root_is_the_rfc_9162_node_of_its_leaves() {
        let (a, b) = ([7; 32], [9; 32]);
        assert_eq!(root(&[a, b]), node(&leaf(&a), &leaf(&b)));
        assert_ne!(root(&[a, b]), root(&[b, a]));
    }
}
