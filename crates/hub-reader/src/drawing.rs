//! Drawings of lines and areas, which most programs cannot show: those that Windows programs copy into documents, and
//! those of the web.

use std::sync::{Arc, LazyLock};

use image::{DynamicImage, RgbaImage};
use resvg::{
    tiny_skia::{Color, Pixmap, Rect, Size, Transform},
    usvg::{Options, Tree, fontdb},
};

/// Whoever drew it had other letters, but these can be read everywhere.
static LETTERS: LazyLock<Arc<fontdb::Database>> = LazyLock::new(|| {
    let mut letters = fontdb::Database::new();
    letters.load_font_data(include_bytes!("../../hub-ui/fonts/Onest-Regular.ttf").to_vec());
    letters.set_serif_family("Onest");
    letters.set_sans_serif_family("Onest");
    letters.set_monospace_family("Onest");
    Arc::new(letters)
});

/// Pixels along the longer side.
const SIDE: f32 = 1600.;

/// Draws it on white paper.
pub fn open(content: &[u8]) -> Option<DynamicImage> {
    const EMF: &[u8] = b" EMF";
    let is_emf = content.get(40..44) == Some(EMF);
    let is_wmf = content.starts_with(&[0xd7, 0xcd, 0xc6, 0x9a]) || content.starts_with(&[1, 0, 9, 0, 0, 3]);
    let converted;
    let svg = if is_emf || is_wmf {
        converted = emf_core::converter::convert_to_svg(content).ok()?;
        converted.as_slice()
    } else {
        content
    };
    let options = Options { fontdb: LETTERS.clone(), font_family: "Onest".into(), ..Options::default() };
    let tree = Tree::from_data(svg, &options).ok()?;
    let mut area = tree.size().to_rect(0., 0.)?;
    if is_emf || is_wmf {
        // Those that made it often got its edges wrong.
        let all = tree.root().abs_bounding_box();
        let (x, y) = (area.width() / 4., area.height() / 4.);
        area = Rect::from_ltrb(
            all.left().clamp(-x, 0.),
            all.top().clamp(-y, 0.),
            all.right().clamp(area.right(), area.right() + x),
            all.bottom().clamp(area.bottom(), area.bottom() + y),
        )?;
    }
    let scale = SIDE / area.width().max(area.height()).max(1.);
    let size = Size::from_wh(area.width(), area.height())?.to_int_size().scale_by(scale)?;
    let mut drawn = Pixmap::new(size.width(), size.height())?;
    drawn.fill(Color::WHITE);
    let place = Transform::from_translate(-area.x(), -area.y()).post_scale(scale, scale);
    resvg::render(&tree, place, &mut drawn.as_mut());
    RgbaImage::from_raw(size.width(), size.height(), drawn.data().to_vec())
        .map(|it| DynamicImage::from(it).to_rgb8().into())
}
