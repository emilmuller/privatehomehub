//! A document with pictures in it, the way somebody tells about a holiday.

use std::{
    fs,
    io::{Cursor, Write as _},
    path::Path,
};

use image::{ImageFormat, ImageReader, imageops::FilterType};
use zip::{ZipWriter, write::SimpleFileOptions};

pub const NAME: &str = "Our road trip.docx";

/// A day, what somebody wrote about it, and photos with what stands below them.
type Day = (&'static str, &'static str, &'static [(&'static str, &'static str)]);

const DAYS: [Day; 5] = [
    (
        "The first lakes",
        "We left at seven, and Leo slept until the first pass. Nobody had told us that water can have this colour.",
        &[
            ("IMG_4283.jpg", "The view from the picnic place"),
            ("IMG_4285.jpg", "The turquoise lake, seen from the pass"),
            ("IMG_4287.jpg", "The crater is deeper than it looks"),
        ],
    ),
    (
        "Ice in July",
        "The boat took two hours. Bring gloves next time, because the wind comes straight from the glacier.",
        &[("IMG_4289.jpg", "This one broke off the day before"), ("IMG_4288.jpg", "The two volcanoes in the evening")],
    ),
    (
        "Three waterfalls",
        "Emma counted three, the map says four. The path to the last one was closed after the rain.",
        &[("IMG_4291.jpg", "The one in the forest"), ("IMG_4292.jpg", "The wide one, from the bridge")],
    ),
    (
        "In the tent",
        "Two nights without a phone signal. The mats are too thin, and everybody wants to come back.",
        &[
            ("IMG_4294.jpg", "Our camp between the pines"),
            ("IMG_4293.jpg", "Potatoes need forty minutes"),
            ("IMG_4295.jpg", "Half past two at night, without any lamp"),
        ],
    ),
    (
        "The way home",
        "It rained all day, which was worth it for this.",
        &[("IMG_4297.jpg", "It ended right in the river"), ("IMG_4299.jpg", "The last evening")],
    ),
];

/// Writes it with the sample photos. Without the internet there are none, and no document either.
pub fn write(photos: &Path) -> anyhow::Result<Option<Vec<u8>>> {
    let mut file = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    let (mut body, mut parts) = (paragraph("Title", "Our road trip to the mountains"), String::new());
    let mut heights = Vec::new();
    let pictures = DAYS.iter().flat_map(|(.., photos)| *photos);
    for (n, (name, _)) in pictures.enumerate() {
        let path = photos.join(name);
        if !path.exists() {
            return Ok(None);
        }
        // Programs that write documents make photos smaller, too.
        let photo = ImageReader::new(Cursor::new(fs::read(path)?)).with_guessed_format()?.decode()?;
        let photo = photo.resize(1400, 1400, FilterType::Triangle).to_rgb8();
        heights.push(WIDTH / photo.width() * photo.height());
        let mut jpeg = Cursor::new(Vec::new());
        photo.write_to(&mut jpeg, ImageFormat::Jpeg)?;
        file.start_file(format!("word/media/image{n}.jpeg"), options)?;
        file.write_all(jpeg.get_ref())?;
        parts += &format!(r#"<Relationship Id="p{n}" Type="{OFFICE}/image" Target="media/image{n}.jpeg"/>"#);
    }
    let mut n = 0;
    for (day, text, photos) in DAYS {
        body += &paragraph("Heading1", day);
        body += &paragraph("Normal", text);
        for (_, caption) in photos {
            body += &picture(n, heights[n]);
            body += &paragraph("Caption", caption);
            n += 1;
        }
    }
    let namespaces = format!(
        r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="{OFFICE}"
        xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="{DRAWING}/main"
        xmlns:pic="{DRAWING}/picture""#
    );
    let styles: String = [("Title", 56), ("Heading1", 36), ("Normal", 22), ("Caption", 18)]
        .map(|(style, size)| {
            let name = if style == "Heading1" { "heading 1" } else { style };
            format!(
                r#"<w:style w:type="paragraph" w:styleId="{style}"><w:name w:val="{name}"/><w:pPr><w:spacing
                w:after="160"/></w:pPr><w:rPr><w:sz w:val="{size}"/></w:rPr></w:style>"#
            )
        })
        .concat();
    let document = format!("<w:document {namespaces}><w:body>{body}</w:body></w:document>");
    let kinds = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels"
        ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="jpeg"
        ContentType="image/jpeg"/><Override PartName="/word/document.xml"
        ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override
        PartName="/word/styles.xml"
        ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#;
    let start = format!(r#"<Relationship Id="d" Type="{OFFICE}/officeDocument" Target="word/document.xml"/>"#);
    parts += &format!(r#"<Relationship Id="s" Type="{OFFICE}/styles" Target="styles.xml"/>"#);
    for (name, content) in [
        ("[Content_Types].xml", kinds.to_owned()),
        ("_rels/.rels", related(&start)),
        ("word/_rels/document.xml.rels", related(&parts)),
        ("word/styles.xml", format!("<w:styles {namespaces}>{styles}</w:styles>")),
        ("word/document.xml", document),
    ] {
        file.start_file(name, options)?;
        file.write_all(format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{content}"#).as_bytes())?;
    }
    Ok(Some(file.finish()?.into_inner()))
}

/// How wide pictures are, which is 12 cm in the unit of these documents.
const WIDTH: u32 = 4_320_000;
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006";

fn related(parts: &str) -> String {
    let namespace = "http://schemas.openxmlformats.org/package/2006/relationships";
    format!(r#"<Relationships xmlns="{namespace}">{parts}</Relationships>"#)
}

fn paragraph(style: &str, text: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
}

fn picture(n: usize, height: u32) -> String {
    let id = n + 1;
    let size = format!(r#"cx="{WIDTH}" cy="{height}""#);
    format!(
        r#"<w:p><w:r><w:drawing><wp:inline><wp:extent {size}/><wp:docPr id="{id}" name="Picture {id}"/><a:graphic>
        <a:graphicData uri="{DRAWING}/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="Picture {id}"/>
        <pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="p{n}"/><a:stretch><a:fillRect/></a:stretch>
        </pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext {size}/></a:xfrm><a:prstGeom prst="rect">
        <a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    )
}
