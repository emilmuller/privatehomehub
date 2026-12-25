//! Shows windows of its own over a board of its own for a few seconds, and saves pictures of that part of the screen.
//!
//!     behind <folder>
//!
//! Each point of the first board has a color that says where it is, so the pictures tell where light came from.

#![allow(non_snake_case, reason = "Windows names its functions this way")]

mod effects;
mod private;
mod rings;

use std::{
    cell::RefCell,
    path::Path,
    time::{Duration, Instant},
};

use effects::{blur, color_matrix, displaced, factory, flood, given, mixed, moved, vivid};
use rings::{Colors, Shape, rings, surface};
use windows::{
    Foundation::Size,
    Graphics::Effects::IGraphicsEffectSource,
    System::DispatcherQueueController,
    UI::{
        Color,
        Composition::{
            CompositionBrush, Compositor, ContainerVisual, Desktop::DesktopWindowTarget, SpriteVisual, Visual,
        },
    },
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Direct2D::{D2D1CreateDevice, ID2D1Device},
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device},
            Dwm::{
                DWM_WINDOW_CORNER_PREFERENCE, DWMWA_BORDER_COLOR, DWMWA_USE_HOSTBACKDROPBRUSH,
                DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmFlush, DwmSetWindowAttribute,
            },
            Dxgi::IDXGIDevice,
            Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
                DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, GetDC, GetDIBits, PAINTSTRUCT, ReleaseDC, SRCCOPY,
                SelectObject, SetDIBitsToDevice,
            },
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            WinRT::{
                Composition::ICompositorDesktopInterop, CreateDispatcherQueueController, DQTAT_COM_STA,
                DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
            },
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
                RegisterClassW, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
                SetWindowPos, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ERASEBKGND,
                WM_NCCALCSIZE, WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
                WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_POPUP,
            },
        },
    },
};
use windows_core::{HSTRING, Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2, Vector3};

const LEFT: i32 = 120;
const TOP: i32 = 120;
const WIDE: i32 = 1160;
const HIGH: i32 = 740;
const CELL: (i32, i32) = (180, 140);
/// How far the test moves a picture.
const BY: f32 = 30.;

thread_local! {
    static BOARD: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

/// Where a point of the board is, as a color.
fn where_it_is(x: i32, y: i32) -> u32 {
    let at = |v: i32, cell: i32| (40 + (v - 20).rem_euclid(cell)) as u32;
    at(x, CELL.0) << 16 | at(y, CELL.1) << 8 | 0x80
}

/// Something with colors, straight lines, circles and fine detail.
fn colorful(x: i32, y: i32) -> u32 {
    let (fx, fy) = (x as f32 / WIDE as f32, y as f32 / HIGH as f32);
    let mut color = [0.95 - 0.7 * fy, 0.35 + 0.4 * fx * (1. - fy), 0.45 + 0.5 * fy];
    let circles = [
        (0.2, 0.3, 0.17, [1., 0.8, 0.1]),
        (0.55, 0.62, 0.22, [0.05, 0.75, 0.6]),
        (0.86, 0.25, 0.14, [0.95, 0.15, 0.35]),
    ];
    for (cx, cy, r, paint) in circles {
        let (dx, dy) = (fx - cx, (fy - cy) * HIGH as f32 / WIDE as f32);
        if dx * dx + dy * dy < r * r {
            color = paint;
        }
    }
    if (x + y).rem_euclid(120) < 14 {
        color = [1., 1., 1.];
    }
    if y.rem_euclid(150) < 5 || x.rem_euclid(230) < 5 {
        color = [0.05, 0.05, 0.12];
    }
    let byte = |c: f32| (c.clamp(0., 1.) * 255.) as u32;
    byte(color[0]) << 16 | byte(color[1]) << 8 | byte(color[2])
}

fn header(high: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: WIDE,
            biHeight: -high,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

unsafe extern "system" fn board(window: HWND, message: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let to = BeginPaint(window, &mut paint);
                BOARD.with_borrow(|board| {
                    let info = header(HIGH);
                    SetDIBitsToDevice(
                        to,
                        0,
                        0,
                        WIDE as u32,
                        HIGH as u32,
                        0,
                        0,
                        0,
                        HIGH as u32,
                        board.as_ptr().cast(),
                        &info,
                        DIB_RGB_COLORS,
                    );
                });
                let _ = EndPaint(window, &paint);
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, a, b),
        }
    }
}

/// A window whose whole area is ours, although it has the frame and the shadow of any other.
unsafe extern "system" fn frameless(window: HWND, message: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_NCCALCSIZE if a.0 != 0 => LRESULT(0),
            _ => DefWindowProcW(window, message, a, b),
        }
    }
}

fn window(framed: bool, place: (i32, i32), size: (i32, i32), is_board: bool) -> Result<HWND> {
    unsafe {
        let class = if is_board { w!("behind-board") } else { w!("behind-glass") };
        let style = if framed { WS_OVERLAPPEDWINDOW } else { WS_POPUP };
        let extra = if is_board { WINDOW_EX_STYLE(0) } else { WS_EX_NOREDIRECTIONBITMAP };
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | extra,
            class,
            w!("Test of glass"),
            WINDOW_STYLE(style.0),
            LEFT + place.0,
            TOP + place.1,
            size.0,
            size.1,
            None,
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )?;
        if framed {
            let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            SetWindowPos(window, None, 0, 0, 0, 0, flags)?;
            let corners: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_DONOTROUND;
            attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE.0, corners.0 as u32);
            attribute(window, DWMWA_BORDER_COLOR.0, 0xfffffffe);
        }
        if !is_board {
            attribute(window, DWMWA_USE_HOSTBACKDROPBRUSH.0, 1);
        }
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        Ok(window)
    }
}

fn attribute(window: HWND, which: i32, value: u32) {
    let set = unsafe {
        DwmSetWindowAttribute(
            window,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(which),
            (&raw const value).cast(),
            4,
        )
    };
    if let Err(error) = set {
        println!("attribute {which} failed: {error}");
    }
}

/// Lets Windows work for a while.
fn wait(millis: u64) {
    let until = Instant::now() + Duration::from_millis(millis);
    while Instant::now() < until {
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn picture(folder: &Path, name: &str) -> Vec<u32> {
    unsafe {
        let _ = DwmFlush();
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, WIDE, HIGH);
        let before = SelectObject(memory, bitmap.into());
        let copied = BitBlt(memory, 0, 0, WIDE, HIGH, Some(screen), LEFT, TOP, SRCCOPY);
        SelectObject(memory, before);
        let mut pixels = vec![0u32; (WIDE * HIGH) as usize];
        let mut info = header(HIGH);
        GetDIBits(memory, bitmap, 0, HIGH as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        if let Err(error) = copied {
            println!("copying the screen failed: {error}");
        }
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        let file = std::fs::File::create(folder.join(format!("{name}.png"))).expect("a file");
        let mut png = png::Encoder::new(std::io::BufWriter::new(file), WIDE as u32, HIGH as u32);
        png.set_color(png::ColorType::Rgb);
        png.write_header().and_then(|mut to| to.write_image_data(&bytes)).expect("a picture");
        println!("saved {name}.png");
        pixels
    }
}

fn sprite(
    compositor: &Compositor,
    brush: &CompositionBrush,
    place: (f32, f32),
    size: (f32, f32),
) -> Result<SpriteVisual> {
    let sprite = compositor.CreateSpriteVisual()?;
    sprite.SetBrush(brush)?;
    sprite.SetOffset(Vector3 { X: place.0, Y: place.1, Z: 0. })?;
    sprite.SetSize(Vector2 { X: size.0, Y: size.1 })?;
    Ok(sprite)
}

fn put(compositor: &Compositor, effect: IGraphicsEffectSource, brush: &CompositionBrush) -> Result<CompositionBrush> {
    let made = factory(compositor, &effect)?.CreateBrush()?;
    made.SetSourceParameter(&HSTRING::from("Behind"), brush)?;
    made.cast()
}

type Try<'a> = (&'a str, Box<dyn Fn((f32, f32)) -> Result<Visual> + 'a>);

const INNER: (f32, f32) = (160., 120.);

fn show(root: &ContainerVisual, tries: Vec<Try>) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for (index, (name, make)) in tries.into_iter().enumerate() {
        let place = ((index as i32 % 6 * CELL.0 + 10) as f32, (index as i32 / 6 * CELL.1 + 10) as f32);
        match make(place).and_then(|visual| root.Children()?.InsertAtTop(&visual)) {
            Ok(()) => println!("{name}: made"),
            Err(error) => println!("{name}: FAILED {error}"),
        }
        names.push(name.to_string());
    }
    Ok(names)
}

/// Says where the light of each try came from, compared with where it is seen.
fn tell(pixels: &[u32], names: &[String], first: (i32, i32)) {
    for (index, name) in names.iter().enumerate() {
        let left = first.0 + index as i32 % 6 * CELL.0 + 10;
        let top = first.1 + index as i32 / 6 * CELL.1 + 10;
        let mut said = String::new();
        for (x, y) in [(80, 60), (20, 20), (140, 20), (4, 60), (156, 60), (80, 4), (80, 116)] {
            let at = |x: i32, y: i32| pixels[((top + y) * WIDE + left + x) as usize];
            let seen = at(x, y);
            let red = (seen >> 16 & 255) as i32;
            let green = (seen >> 8 & 255) as i32;
            let real = where_it_is(left + x, top + y);
            let (dx, dy) = (red - (real >> 16 & 255) as i32, green - (real >> 8 & 255) as i32);
            said += &format!("  ({x},{y}) {seen:06x} moved {dx:+},{dy:+}");
        }
        println!("{name}:{said}");
    }
}

fn root(compositor: &Compositor, window: HWND) -> Result<(DesktopWindowTarget, ContainerVisual)> {
    let interop: ICompositorDesktopInterop = compositor.cast()?;
    let target = unsafe { interop.CreateDesktopWindowTarget(window, false)? };
    let root = compositor.CreateContainerVisual()?;
    root.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
    target.SetRoot(&root)?;
    Ok((target, root))
}

fn paint(board: HWND, color: fn(i32, i32) -> u32) {
    BOARD.set((0..WIDE * HIGH).map(|i| color(i % WIDE, i / WIDE)).collect());
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(board), None, false);
    }
    wait(120);
}

/// The documented way: `CreateHostBackdropBrush`.
fn documented(compositor: &Compositor, root: &ContainerVisual) -> Result<Vec<String>> {
    let host = || -> Result<CompositionBrush> { compositor.CreateHostBackdropBrush()?.cast() };
    let plain = |brush: &CompositionBrush, place| sprite(compositor, brush, place, INNER)?.cast::<Visual>();
    let with = |effect: fn(IGraphicsEffectSource) -> IGraphicsEffectSource| {
        move |place| plain(&put(compositor, effect(given("Behind")), &host()?)?, place)
    };
    show(
        root,
        vec![
            ("raw", Box::new(move |place| plain(&host()?, place))),
            ("blur 12", Box::new(with(|from| blur("Blur", 12., from)))),
            ("moved right by 30", Box::new(with(|from| moved("Moved", [1., 0., 0., 1., BY, 0.], from)))),
            ("half as large", Box::new(with(|from| moved("Moved", [0.5, 0., 0., 0.5, 40., 30.], from)))),
            (
                "blur, then moved",
                Box::new(with(|from| moved("Moved", [1., 0., 0., 1., BY, 0.], blur("Blur", 6., from)))),
            ),
            (
                "color matrix",
                Box::new(with(|from| {
                    let mut same = [0.; 20];
                    for i in 0..4 {
                        same[i * 5] = 1.;
                    }
                    color_matrix("Matrix", same, from)
                })),
            ),
            (
                "vivid, less light",
                Box::new(with(|from| {
                    mixed("Mix", [0., 0.17, 1., 0.], vivid("Vivid", 1.8, from), flood("Tone", [0.05, 0.05, 0.06, 0.83]))
                })),
            ),
            ("displacement map", Box::new(with(|from| displaced("Map", 20., from, flood("Same", [0.7, 0.5, 0., 1.]))))),
            (
                "picture of a sprite over the desktop",
                Box::new(move |place| {
                    let source = sprite(compositor, &host()?, (0., 0.), INNER)?;
                    let picture = surface(compositor, &source.cast()?, Size { Width: INNER.0, Height: INNER.1 })?;
                    let brush = compositor.CreateSurfaceBrushWithSurface(&picture)?;
                    brush.SetOffset(Vector2 { X: BY, Y: 0. })?;
                    plain(&brush.cast()?, place)
                }),
            ),
            (
                "what the window has below, moved",
                Box::new(move |place| {
                    let below = sprite(compositor, &host()?, place, INNER)?;
                    let both = compositor.CreateContainerVisual()?;
                    both.Children()?.InsertAtTop(&below)?;
                    let own: CompositionBrush = compositor.CreateBackdropBrush()?.cast()?;
                    let brush = put(compositor, moved("Moved", [1., 0., 0., 1., BY, 0.], given("Behind")), &own)?;
                    both.Children()?.InsertAtTop(&sprite(compositor, &brush, place, INNER)?)?;
                    both.cast()
                }),
            ),
        ],
    )
}

/// The way Windows does it itself: a visual that shows everything on the screen.
fn undocumented(window: HWND, device: &ID2D1Device, keep: &mut Vec<Box<dyn std::any::Any>>) -> Result<Vec<String>> {
    let (compositor, direct) = private::compositor(device)?;
    println!("private compositor: made");
    private::allow(window);
    let (target, root) = root(&compositor, window)?;
    let area = RECT { left: LEFT, top: TOP, right: LEFT + WIDE, bottom: TOP + HIGH };
    // Without anything around it, a visual of DirectComposition cannot be asked for its size.
    let others = || -> Result<Visual> {
        let seen = private::others(window, &direct, area, &[window])?;
        let around = unsafe { direct.CreateVisual()? };
        unsafe { around.AddVisual(&seen, true, None)? };
        let visual: Visual = around.cast()?;
        visual.SetSize(Vector2 { X: WIDE as f32, Y: HIGH as f32 })?;
        Ok(visual)
    };
    let compositor = &compositor;
    // The window lies at (20, 440) on the board.
    let picture = |from: (f32, f32)| -> Result<CompositionBrush> {
        let brush = compositor.CreateSurfaceBrushWithSurface(&surface(
            compositor,
            &others()?,
            Size { Width: WIDE as f32, Height: HIGH as f32 },
        )?)?;
        brush.SetStretch(windows::UI::Composition::CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.)?;
        brush.SetVerticalAlignmentRatio(0.)?;
        brush.SetTransformMatrix(Matrix3x2 { M11: 1., M12: 0., M21: 0., M22: 1., M31: -from.0, M32: -from.1 })?;
        brush.cast()
    };
    let at = |place: (f32, f32)| (20. + place.0, 440. + place.1);
    let picture = &picture;
    let names = show(
        &root,
        vec![
            (
                "private, directly",
                Box::new(|place| {
                    let visual = others()?;
                    let inside = compositor.CreateContainerVisual()?;
                    inside.SetSize(Vector2 { X: INNER.0, Y: INNER.1 })?;
                    inside.SetOffset(Vector3 { X: place.0, Y: place.1, Z: 0. })?;
                    inside.SetClip(&compositor.CreateInsetClip()?)?;
                    visual.SetOffset(Vector3 { X: -at(place).0, Y: -at(place).1, Z: 0. })?;
                    inside.Children()?.InsertAtTop(&visual)?;
                    inside.cast()
                }),
            ),
            ("private, picture", Box::new(move |place| sprite(compositor, &picture(at(place))?, place, INNER)?.cast())),
            (
                "private, picture moved right by 30",
                Box::new(move |place| {
                    let from = at(place);
                    sprite(compositor, &picture((from.0 - BY, from.1))?, place, INNER)?.cast()
                }),
            ),
            (
                "private, picture blurred",
                Box::new(move |place| {
                    let brush = put(compositor, blur("Blur", 12., given("Behind")), &picture(at(place))?)?;
                    sprite(compositor, &brush, place, INNER)?.cast()
                }),
            ),
            (
                "private, picture of the blurred picture",
                Box::new(move |place| {
                    let brush = put(compositor, blur("Blur", 12., given("Behind")), &picture(at(place))?)?;
                    let source: Visual = sprite(compositor, &brush, (0., 0.), INNER)?.cast()?;
                    let again = surface(compositor, &source, Size { Width: INNER.0, Height: INNER.1 })?;
                    sprite(compositor, &compositor.CreateSurfaceBrushWithSurface(&again)?.cast()?, place, INNER)?.cast()
                }),
            ),
        ],
    )?;
    unsafe { direct.Commit()? };
    keep.push(Box::new((compositor.clone(), direct, target, root)));
    Ok(names)
}

/// A whole window of glass. `behind` gives what is on the screen from there on, in the size asked for.
fn pane(
    compositor: &Compositor,
    root: &ContainerVisual,
    size: (f32, f32),
    behind: &dyn Fn((f32, f32)) -> Result<CompositionBrush>,
) -> Result<usize> {
    const MARGIN: f32 = 40.;
    let large = (size.0 + 2. * MARGIN, size.1 + 2. * MARGIN);
    let soft = put(compositor, blur("Blur", 5., vivid("Vivid", 1.4, given("Behind"))), &behind((-MARGIN, -MARGIN))?)?;
    let soft = sprite(compositor, &soft, (0., 0.), large)?;
    let picture = surface(compositor, &soft.cast()?, Size { Width: large.0, Height: large.1 })?;
    let shape = Shape { size, radius: 20., edge: 20., height: 22., base: 14. };
    // The corners that nothing covers show the desktop.
    let all = compositor.CreateContainerVisual()?;
    all.SetSize(Vector2 { X: size.0, Y: size.1 })?;
    let around = compositor.CreateRoundedRectangleGeometry()?;
    around.SetSize(Vector2 { X: size.0, Y: size.1 })?;
    around.SetCornerRadius(Vector2 { X: shape.radius, Y: shape.radius })?;
    all.SetClip(&compositor.CreateGeometricClipWithGeometry(&around)?)?;
    let flat = compositor.CreateSurfaceBrushWithSurface(&picture)?;
    flat.SetStretch(windows::UI::Composition::CompositionStretch::None)?;
    flat.SetHorizontalAlignmentRatio(0.)?;
    flat.SetVerticalAlignmentRatio(0.)?;
    flat.SetOffset(Vector2 { X: -MARGIN, Y: -MARGIN })?;
    all.Children()?.InsertAtTop(&sprite(compositor, &flat.cast()?, (0., 0.), size)?)?;
    let made = rings(compositor, &shape, &picture, MARGIN, Some(&Colors::new(compositor)?), &all)?;
    root.Children()?.InsertAtTop(&all)?;
    Ok(made)
}

fn main() -> Result<()> {
    let folder = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let folder = Path::new(&folder);
    std::fs::create_dir_all(folder).expect("a folder");
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)? };
    let _queue: DispatcherQueueController = unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?
    };
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        for (name, answers) in
            [(w!("behind-board"), board as unsafe extern "system" fn(_, _, _, _) -> _), (w!("behind-glass"), frameless)]
        {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(answers),
                hInstance: instance,
                lpszClassName: name,
                ..Default::default()
            });
        }
    }
    BOARD.set((0..WIDE * HIGH).map(|i| where_it_is(i % WIDE, i / WIDE)).collect());
    let below = window(false, (0, 0), (WIDE, HIGH), true)?;
    println!("dpi {}", unsafe { GetDpiForWindow(below) });
    wait(200);
    let empty = picture(folder, "0-board");
    let probe = empty[(300 * WIDE + 300) as usize];
    println!("board shows {probe:06x}, painted {:06x}", where_it_is(300, 300));

    // First what works at all.
    let first = window(false, (20, 20), (6 * CELL.0, 2 * CELL.1), false)?;
    let compositor = Compositor::new()?;
    let (target, inside) = root(&compositor, first)?;
    let names = documented(&compositor, &inside)?;
    let second = window(false, (20, 440), (6 * CELL.0, CELL.1), false)?;
    let mut device = None::<ID3D11Device>;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    let device: IDXGIDevice = device.expect("a device").cast()?;
    let device = unsafe { D2D1CreateDevice(&device, None)? };
    let mut keep = Vec::new();
    let others = undocumented(second, &device, &mut keep);
    wait(700);
    let seen = picture(folder, "1-what-works");
    tell(&seen, &names, (20, 20));
    match others {
        Ok(names) => tell(&seen, &names, (20, 440)),
        Err(error) => println!("the private way: FAILED {error}"),
    }
    // Whether it is live: the board moves its colors, and a picture is taken soon after.
    BOARD.set((0..WIDE * HIGH).map(|i| where_it_is(i % WIDE, i / WIDE) ^ 0x0000ff).collect());
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(below), None, false);
    }
    wait(40);
    let changed = picture(folder, "2-changed");
    for (name, y) in [("documented", 80), ("private", 500)] {
        let at = (y * WIDE + 100) as usize;
        println!("live, {name}: {:06x} became {:06x}", seen[at], changed[at]);
    }
    drop((target, inside));
    drop(keep);
    unsafe {
        DestroyWindow(first)?;
        DestroyWindow(second)?;
    }

    // Then whole windows of glass over something colorful.
    paint(below, colorful);
    let size = (520, 600);
    let sizes = (size.0 as f32, size.1 as f32);
    let one = window(true, (40, 60), size, false)?;
    let (target, inside) = root(&compositor, one)?;
    let host = |_: (f32, f32)| -> Result<CompositionBrush> { compositor.CreateHostBackdropBrush()?.cast() };
    println!("glass, documented: {:?}", pane(&compositor, &inside, sizes, &host));
    let two = window(true, (600, 60), size, false)?;
    let mut kept = Vec::<Box<dyn std::any::Any>>::new();
    let made = private::compositor(&device).and_then(|(compositor, direct)| {
        private::allow(two);
        let (target, inside) = root(&compositor, two)?;
        let area = RECT { left: LEFT, top: TOP, right: LEFT + WIDE, bottom: TOP + HIGH };
        let seen = private::others(two, &direct, area, &[two])?;
        let around = unsafe { direct.CreateVisual()? };
        unsafe { around.AddVisual(&seen, true, None)? };
        let all: Visual = around.cast()?;
        all.SetSize(Vector2 { X: WIDE as f32, Y: HIGH as f32 })?;
        let picture = surface(&compositor, &all, Size { Width: WIDE as f32, Height: HIGH as f32 })?;
        let behind = |from: (f32, f32)| -> Result<CompositionBrush> {
            let brush = compositor.CreateSurfaceBrushWithSurface(&picture)?;
            brush.SetStretch(windows::UI::Composition::CompositionStretch::None)?;
            brush.SetHorizontalAlignmentRatio(0.)?;
            brush.SetVerticalAlignmentRatio(0.)?;
            brush.SetOffset(Vector2 { X: -(600. + from.0), Y: -(60. + from.1) })?;
            brush.cast()
        };
        let made = pane(&compositor, &inside, sizes, &behind)?;
        unsafe { direct.Commit()? };
        kept.push(Box::new((compositor.clone(), direct, target, inside, picture)));
        Ok(made)
    });
    println!("glass, private: {made:?}");
    wait(700);
    picture(folder, "3-glass");
    // The board without glass, to see the shadow and what is behind the corners.
    BOARD.set(vec![0xffffff; (WIDE * HIGH) as usize]);
    paint(below, |_, _| 0xffffff);
    wait(200);
    picture(folder, "4-glass-over-white");
    let _ = (target, inside, kept, Color::default(), POINT::default(), COLORREF::default());
    Ok(())
}
