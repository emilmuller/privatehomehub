//! Pages of plain text, like the ones that airlines and municipalities send.

/// A PDF with these lines on each page. Only letters of English come out right.
pub fn pdf(pages: &[Vec<String>]) -> Vec<u8> {
    const CATALOG: usize = 1;
    const TREE: usize = 2;
    const FONT: usize = 3;
    const FIRST: usize = 4;
    let kids: Vec<String> = (0..pages.len()).map(|page| format!("{} 0 R", FIRST + 2 * page)).collect();
    let mut objects = vec![
        format!("<</Type/Catalog/Pages {TREE} 0 R>>"),
        format!("<</Type/Pages/Kids[{}]/Count {}>>", kids.join(" "), pages.len()),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_owned(),
    ];
    for (number, lines) in pages.iter().enumerate() {
        let mut text = String::from("BT /F1 11 Tf 14 TL 60 780 Td\n");
        for line in lines {
            text += &format!("({}) Tj T*\n", line.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)"));
        }
        text += "ET";
        objects.push(format!(
            "<</Type/Page/Parent {TREE} 0 R/MediaBox[0 0 595 842]/Contents {} 0 R/Resources<</Font<</F1 {FONT} 0 R>>>>>>",
            FIRST + 2 * number + 1
        ));
        objects.push(format!("<</Length {}>>stream\n{text}\nendstream", text.len()));
    }
    let mut pdf = String::from("%PDF-1.4\n");
    let mut places = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        places.push(pdf.len());
        pdf += &format!("{} 0 obj {object} endobj\n", index + 1);
    }
    let start = pdf.len();
    pdf += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for place in places {
        pdf += &format!("{place:010} 00000 n \n");
    }
    pdf += &format!("trailer <</Size {}/Root {CATALOG} 0 R>>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1);
    pdf.into_bytes()
}
