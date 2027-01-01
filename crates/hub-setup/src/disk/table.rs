use std::ops::Range;

const SECTOR: usize = 512;
/// The list of partitions, as everybody makes it: 128 of them with 128 bytes each.
const LIST: usize = 128 * 128;
/// What is at the end of the disk: the list again, and then the header again.
const END: usize = LIST + SECTOR;

// Where things are in the header.
const LENGTH: u32 = 92;
const PRINT: Range<usize> = 16..20;
const THIS: Range<usize> = 24..32;
const OTHER: Range<usize> = 32..40;
const LAST_USABLE: Range<usize> = 48..56;
const LIST_AT: Range<usize> = 72..80;
const COUNT: Range<usize> = 80..84;
const EACH: Range<usize> = 84..88;
const PRINT_OF_LIST: Range<usize> = 88..92;

/// Makes the partition table (GPT) in the beginning of an image fit a disk with this many bytes. Returns what belongs at the
/// end of the disk, if there is something to do.
///
/// An image is smaller than the disk it's written to, and so its table ends where the image does. Windows corrects that as
/// soon as it sees the disk, and then says that the list of partitions is right in front of the first one, where it isn't.
/// Nothing but Windows finds the partitions after that. It leaves a table alone that is right.
pub fn fit(beginning: &mut [u8], size: u64) -> Option<Vec<u8>> {
    let last = (size / SECTOR as u64).checked_sub(1)?;
    let (boot, rest) = beginning.split_at_mut_checked(SECTOR)?;
    let (header, rest) = rest.split_at_mut_checked(SECTOR)?;
    let list = &rest[..LIST.min(rest.len())];
    let length = header[12..16] == LENGTH.to_le_bytes();
    let has_one = header.starts_with(b"EFI PART") && length && header[THIS] == 1u64.to_le_bytes();
    let is_usual = header[LIST_AT] == 2u64.to_le_bytes()
        && header[COUNT] == 128u32.to_le_bytes()
        && header[EACH] == 128u32.to_le_bytes();
    let is_whole = header[PRINT] == print_of(header) && header[PRINT_OF_LIST] == crc(list);
    if !(has_one && is_usual && is_whole) || header[OTHER] == last.to_le_bytes() {
        return None;
    }
    let end_of_list = last - (LIST / SECTOR) as u64;
    header[OTHER].copy_from_slice(&last.to_le_bytes());
    header[LAST_USABLE].copy_from_slice(&(end_of_list - 1).to_le_bytes());
    let print = print_of(header);
    header[PRINT].copy_from_slice(&print);
    // Programs that don't know this kind of table see one partition here that has all of the disk.
    if boot[450] == 0xee {
        boot[458..462].copy_from_slice(&u32::try_from(last).unwrap_or(u32::MAX).to_le_bytes());
    }
    let mut end = Vec::with_capacity(END);
    end.extend_from_slice(list);
    end.extend_from_slice(header);
    let header = &mut end[LIST..];
    header[THIS].copy_from_slice(&last.to_le_bytes());
    header[OTHER].copy_from_slice(&1u64.to_le_bytes());
    header[LIST_AT].copy_from_slice(&end_of_list.to_le_bytes());
    let print = print_of(header);
    header[PRINT].copy_from_slice(&print);
    Some(end)
}

/// The header has this in it, made as if it weren't there yet.
fn print_of(header: &[u8]) -> [u8; 4] {
    let mut header = header[..LENGTH as usize].to_vec();
    header[PRINT].fill(0);
    crc(&header)
}

fn crc(bytes: &[u8]) -> [u8; 4] {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum().to_le_bytes()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// The beginning of an image with this many bytes that has one partition.
    pub fn beginning(image: u64) -> Vec<u8> {
        let mut all = vec![0; 2 * SECTOR + LIST];
        all[450] = 0xee;
        all[454] = 1;
        (all[510], all[511]) = (0x55, 0xaa);
        all[2 * SECTOR..][..16].fill(7);
        let print = crc(&all[2 * SECTOR..]);
        let header = &mut all[SECTOR..2 * SECTOR];
        header[..8].copy_from_slice(b"EFI PART");
        header[12..16].copy_from_slice(&LENGTH.to_le_bytes());
        header[THIS].copy_from_slice(&1u64.to_le_bytes());
        header[OTHER].copy_from_slice(&(image / 512 - 1).to_le_bytes());
        header[LIST_AT].copy_from_slice(&2u64.to_le_bytes());
        header[COUNT].copy_from_slice(&128u32.to_le_bytes());
        header[EACH].copy_from_slice(&128u32.to_le_bytes());
        header[PRINT_OF_LIST].copy_from_slice(&print);
        let print = print_of(header);
        header[PRINT].copy_from_slice(&print);
        all
    }

    /// The numbers of the stick that Windows changed, which another program had computed.
    #[test]
    fn the_numbers_are_those_of_others() {
        let header = "4546492050415254000001005c000000775d8544000000000100000000000000591acd01000000000008000000000000\
                      381acd01000000006facd1105220e64bb520267cab01752802000000000000008000000080000000474f1161";
        let header: Vec<u8> =
            (0..header.len()).step_by(2).map(|at| u8::from_str_radix(&header[at..at + 2], 16).unwrap()).collect();
        assert_eq!(header.len(), 92);
        assert_eq!(header[PRINT], print_of(&header));
    }

    #[test]
    fn a_table_fits_the_disk() {
        let (image, size) = (1 << 20, 30_218_842 * 512);
        let mut all = beginning(image);
        let end = fit(&mut all, size).unwrap();
        assert_eq!(end.len(), 33 * 512);
        let at = |bytes: &[u8], range: Range<usize>| u64::from_le_bytes(bytes[range].try_into().unwrap());
        let (first, second) = (&all[SECTOR..2 * SECTOR], &end[LIST..]);
        assert_eq!((at(first, THIS), at(first, OTHER)), (1, 30_218_841));
        assert_eq!((at(second, THIS), at(second, OTHER)), (30_218_841, 1));
        assert_eq!((at(first, LIST_AT), at(second, LIST_AT)), (2, 30_218_809));
        assert_eq!((at(first, LAST_USABLE), at(second, LAST_USABLE)), (30_218_808, 30_218_808));
        assert_eq!(all[2 * SECTOR..], end[..LIST]);
        assert!([first, second].iter().all(|one| one[PRINT] == print_of(one)));
        assert_eq!(all[458..462], 30_218_841u32.to_le_bytes());

        // There is nothing left to do now, and nothing for something else.
        assert_eq!(fit(&mut all, size), None);
        assert_eq!(fit(&mut vec![7; 1 << 20], size), None);
        assert_eq!(fit(&mut beginning(image)[..1000], size), None);
        let mut broken = beginning(image);
        broken[2 * SECTOR] = 8;
        assert_eq!(fit(&mut broken, size), None);
    }
}
