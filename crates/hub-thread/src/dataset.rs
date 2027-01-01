//! A new Thread network, for a home that has none.

/// Those between the channels that Wi-Fi uses most.
const QUIET: [u8; 3] = [15, 20, 25];
/// All channels from 11 to 26, the way Thread writes them.
const ALL: [u8; 6] = [0, 4, 0x00, 0x1F, 0xFF, 0xE0];
/// A new key for the messages every 28 days, and what is usual for everything else.
const RULES: [u8; 4] = [0x02, 0xA0, 0xF7, 0xF8];

/// The active operational dataset of a network that nobody else has, with new keys.
pub fn new_network() -> Vec<u8> {
    let random = |length: usize| {
        let mut bytes = vec![0; length];
        hub_primitives::random(&mut bytes);
        bytes
    };
    let id = random(2);
    let name = format!("HomeHub-{:02X}{:02X}", id[0], id[1]);
    // Addresses inside of the network begin with this, and `fd` says that nobody else knows them.
    let mut prefix = random(8);
    prefix[0] = 0xFD;
    // This number would mean all networks.
    let number = if id == [0xFF, 0xFF] { vec![0xFF, 0xFE] } else { id };
    let channel = QUIET[usize::from(random(1)[0]) % QUIET.len()];
    // The first version of this network.
    let entries: [(u8, Vec<u8>); 10] = [
        (14, vec![0, 0, 0, 0, 0, 1, 0, 0]),
        (0, vec![0, 0, channel]),
        (53, ALL.to_vec()),
        (2, random(8)),
        (7, prefix),
        (5, random(16)),
        (3, name.into_bytes()),
        (1, number),
        (4, random(16)),
        (12, RULES.to_vec()),
    ];
    entries.into_iter().flat_map(|(kind, value)| [vec![kind, value.len() as u8], value].concat()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_network_has_everything() {
        let network = new_network();
        let (mut rest, mut kinds) = (network.as_slice(), Vec::new());
        while let [kind, length, after @ ..] = rest {
            kinds.push(*kind);
            rest = &after[usize::from(*length)..];
        }
        kinds.sort_unstable();
        assert_eq!(kinds, [0, 1, 2, 3, 4, 5, 7, 12, 14, 53]);
        assert_ne!(network, new_network());
    }
}
