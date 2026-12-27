//! Knows the websites that are only for adults, so that the assistant of a child doesn't open them.
//!
//! The list is a part of the hub, and nobody else hears what is looked up in it. It can't know every such website. Whoever
//! wants to know what is on it finds a program for that in `data/make.py`, because the hub only has the beginning of a
//! hash for each: nobody comes across their names here.

use sha2::{Digest, Sha256};

const LENGTH: usize = 5;

static SITES: &[u8] = include_bytes!("../data/sites.bin");

/// Whether this address, or this host, belongs to a website with pornography or gambling.
pub fn is_adult(address: &str) -> bool {
    let Some(host) = hub_sites::host(address) else { return false };
    let mut rest = host.strip_prefix("www.").unwrap_or(&host);
    loop {
        if is_known(rest) {
            return true;
        }
        match rest.split_once('.') {
            Some((_, above)) if above.contains('.') => rest = above,
            _ => return false,
        }
    }
}

fn is_known(name: &str) -> bool {
    let (hashes, _) = SITES.as_chunks::<LENGTH>();
    let hash = Sha256::digest(name);
    hash.first_chunk().is_some_and(|start| hashes.binary_search(start).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_knows_them_by_any_address() {
        for address in
            ["https://www.pornhub.com/", "pornhub.com", "http://de.PornHub.com:80/x?y", "https://bet365.com."]
        {
            assert!(is_adult(address), "{address}");
        }
    }

    #[test]
    fn everything_else_is_for_everybody() {
        for address in [
            "https://en.wikipedia.org/wiki/Puberty",
            "https://www.scarleteen.com/",
            "https://www.thetrevorproject.org",
            "https://www.plannedparenthood.org/learn/teens",
            "https://ung.no",
            "https://www.reddit.com/r/homework",
            "https://co.uk",
            "https://notpornhub.com.example.org",
            "",
        ] {
            assert!(!is_adult(address), "{address}");
        }
    }

    #[test]
    fn the_list_is_in_order() {
        let (hashes, rest) = SITES.as_chunks::<LENGTH>();
        assert!(rest.is_empty() && hashes.len() > 40_000 && hashes.is_sorted());
    }
}
