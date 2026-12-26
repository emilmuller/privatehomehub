use std::{fs, path::Path};

use super::*;

/// Files that Excel's, Stata's and other formats' own libraries for Python wrote.
fn sample(name: &str) -> Glance {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples").join(name);
    glance(name, "", fs::File::open(file).unwrap()).unwrap()
}

fn of(name: &str, content: impl AsRef<[u8]> + Send + Sync) -> Glance {
    glance(name, "", io::Cursor::new(content)).unwrap()
}

/// Names and contents of the columns.
fn columns(table: &Table) -> Vec<(&str, &str)> {
    table.columns.iter().map(|column| (&*column.name, &*column.holds)).collect()
}

#[test]
fn a_workbook_shows_its_sheets_and_columns() {
    let glance = sample("budget.xlsx");
    assert_eq!(glance.facts[0], ("Title", "Budsjett 2024".into()));
    let [costs, sums] = &glance.tables[..] else { panic!("{glance:?}") };
    assert_eq!((costs.name.as_deref(), costs.above.as_str()), (Some("Utgifter"), "Husholdning 2024"));
    assert_eq!((costs.count, sums.count), (Count::Exactly(60), Count::Exactly(2)));
    let expected = [
        ("Dato", "date, 2024-01-03 to 2024-06-28"),
        ("Tekst", "one of Lønn, Rema 1000 Løren, Strøm"),
        ("Beløp", "number, one of -1200, -321.5, 41000"),
        ("Konto", "one of Felles, Sparing"),
    ];
    assert_eq!(columns(costs), expected);
    assert_eq!(costs.last[1], ["2024-06-28", "Lønn", "41000", "Sparing"]);

    let open = sample("budget.ods");
    assert_eq!(open.tables[0].count, Count::Exactly(60));
    assert_eq!(open.tables[0].columns[0], costs.columns[0]);
}

#[test]
fn a_survey_says_what_its_numbers_stand_for() {
    for name in ["survey.dta", "survey.sav", "survey.zsav"] {
        let glance = sample(name);
        assert_eq!(glance.facts[0], ("Title", "Household survey 2024".into()), "{name}");
        let [table] = &glance.tables[..] else { panic!("{glance:?}") };
        assert_eq!(table.count, Count::Exactly(40));
        let sex = &table.columns[1];
        assert_eq!((&*sex.name, &*sex.holds), ("sex", "number, 1 = Male, 2 = Female"));
        assert_eq!(sex.about, "Sex of respondent");
        assert_eq!(table.first[1], ["2", "2", "71.5", "Bergen", "1953-02-28"], "{name}");
    }
    let table = &sample("survey.parquet").tables[0];
    assert_eq!((table.count, columns(table)[4]), (Count::Exactly(40), ("born", "date")));
    assert_eq!(table.first[1][..4], ["2", "2", "71.5", "Bergen"]);
}

#[test]
fn a_database_shows_its_tables() {
    let glance = sample("app.db");
    let [notes, empty] = &glance.tables[..] else { panic!("{glance:?}") };
    let expected =
        [("id", "number"), ("title", "text"), ("written at", "date, 2024-05-01 to 2024-05-28"), ("weight", "number")];
    assert_eq!(columns(notes), expected);
    assert_eq!(notes.first[0], ["1", "Note 1", "2024-05-02", "0.5"]);
    assert_eq!(notes.last[1], ["199", "Note 199", "2024-05-04", "99.5"]);
    assert_eq!((columns(empty), empty.count), (vec![("a", ""), ("b", "")], Count::Exactly(0)));
}

#[test]
fn an_archive_lists_what_is_in_it() {
    assert_eq!(sample("tax.7z").others, ["Skatt/2023.pdf"]);
    assert_eq!(sample("backup.tar.gz").others, ["home/notes.txt"]);
    let zip = crate::office::tests::archive(&[("Ferie/IMG_1.jpg", b"x"), ("les meg.txt", b"y")]);
    assert_eq!(of("a.zip", zip).others, ["Ferie/IMG_1.jpg", "les meg.txt"]);
}

#[test]
fn a_song_says_who_made_it() {
    let glance = sample("song.mp3");
    let facts: Vec<&str> = glance.facts.iter().map(|(_, value)| &**value).collect();
    assert_eq!((&*glance.kind, &facts[..]), ("Audio (MP3)", &["0:03", "Bursdagssang", "Mormor", "Hjemme"][..]));
}

#[test]
fn a_list_of_a_bank_is_a_table() {
    let list = "Kontoutskrift\n\nDato;Forklaring;Ut\n02.01.2024;\"Rema; Løren\";321,50\n15.03.2024;Lønn;\n30.12.2024;Strøm;1 200,00\n";
    let glance = of("utskrift.csv", list);
    let [table] = &glance.tables[..] else { panic!("{glance:?}") };
    let expected = [("Dato", "date, 02.01.2024 to 30.12.2024"), ("Forklaring", "text"), ("Ut", "number")];
    assert_eq!((columns(table), &*table.above, table.count), (expected.into(), "Kontoutskrift", Count::Exactly(3)));
    assert_eq!(table.first[0], ["02.01.2024", "Rema; Løren", "321,50"]);
    // Nobody named these.
    assert_eq!(columns(&of("a.csv", "1,2\n3,4\n5,6").tables[0]), [("Column 1", "number"), ("Column 2", "number")]);
    // Windows wrote its letters like this for a long time.
    assert_eq!(columns(&of("a.csv", b"Kj\xf8p;Pris\nMelk;12\n").tables[0]), [("Kjøp", "text"), ("Pris", "number")]);
}

#[test]
fn records_in_lines_are_a_table() {
    let lines: String = (0..300).map(|n| format!("{{\"n\":{n},\"level\":\"info\"}}\n")).collect();
    let table = &of("log.jsonl", lines).tables[0];
    assert_eq!((table.count, table.columns.len()), (Count::Exactly(300), 2));
}

#[test]
fn a_huge_table_takes_no_longer_than_a_small_one() {
    /// A table of a hundred gigabytes, which nobody has to keep anywhere.
    struct Huge(u64, u64);
    const LEN: u64 = 100 << 30;
    impl Read for Huge {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            const ROW: &[u8] = b"2024-01-02,Oslo,12.5\n";
            let len = into.len().min((LEN - self.0) as usize);
            for (byte, at) in into[..len].iter_mut().zip(self.0..) {
                *byte = if at < 21 { b"date      ,town,value\n"[at as usize] } else { ROW[(at % 21) as usize] };
            }
            self.0 += len as u64;
            self.1 += len as u64;
            Ok(len)
        }
    }
    impl Seek for Huge {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0 = match to {
                SeekFrom::Start(at) => at,
                SeekFrom::End(by) => LEN.saturating_add_signed(by),
                SeekFrom::Current(by) => self.0.saturating_add_signed(by),
            };
            Ok(self.0)
        }
    }
    let mut huge = Huge(0, 0);
    let glance = glance("huge.csv", "", &mut huge).unwrap();
    assert!(huge.1 < 1 << 20, "{} bytes were read", huge.1);
    assert!(matches!(glance.tables[0].count, Count::About(5_000_000_000..5_200_000_000)), "{glance:?}");
}

#[test]
fn what_nobody_knows_still_says_something() {
    let mut bytes: Vec<u8> = (0..40_000_u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8 | 0x80).collect();
    bytes.splice(100..100, *b"Saved by the washing machine\0");
    let glance = of("log.xyz", &bytes);
    assert_eq!((&*glance.kind, &*glance.text), ("Unknown kind of file", "Saved by the washing machine"));
    assert_eq!(of("a.xlsx", b"PK\x03\x04 broken").tables, []);
    assert_eq!(of("a.txt", "").kind, "Empty file");
    let cut = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples/survey.dta")).unwrap();
    // Whatever is cut or damaged must not stop anybody.
    for len in (0..cut.len()).step_by(37) {
        of("survey.dta", &cut[..len]);
    }
}

#[test]
fn a_disk_that_fails_is_no_damaged_file() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("no disk"))
        }
    }
    impl Seek for Broken {
        fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
            Ok(100)
        }
    }
    assert_eq!(glance("a.csv", "", Broken).unwrap_err().to_string(), "no disk");
}

#[test]
fn it_fits_where_it_has_to() {
    let names: Vec<String> = (0..900).map(|n| format!("question_{n}")).collect();
    let row = vec!["1"; 900].join(",");
    let glance = of("survey.csv", format!("{}\n{row}\n{row}\n", names.join(",")));
    for room in [300, 1_000, 4_000] {
        let text = glance.show(room);
        assert!(text.chars().count() < room + 250, "{} characters for {room}:\n{text}", text.chars().count());
        assert!(text.contains("2 rows, 900 columns") && text.contains("more"), "{text}");
    }
}
