#![allow(unsafe_code, dead_code)]
use std::{
    cell::RefCell,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use windows::{
    Foundation::MemoryBuffer,
    Graphics::DirectX::{DirectXPixelFormat, DirectXPrimitiveTopology},
    System::DispatcherQueueController,
    UI::{
        Color,
        Composition::{
            CompositionBitmapInterpolationMode, CompositionVisualSurface, Compositor, ContainerVisual,
            Desktop::DesktopWindowTarget, ICompositionSurface, Scenes::*, Visual,
        },
    },
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Direct2D::D2D1CreateDevice,
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice},
            DirectComposition::IDCompositionDesktopDevice,
            Dwm::{DWMWA_BORDER_COLOR, DWMWINDOWATTRIBUTE, DwmFlush, DwmSetWindowAttribute},
            Dxgi::IDXGIDevice,
            Gdi::*,
        },
        System::{
            Diagnostics::ToolHelp::*,
            LibraryLoader::GetModuleHandleW,
            Performance::*,
            WinRT::{
                Composition::ICompositorDesktopInterop, CreateDispatcherQueueController, DQTAT_COM_NONE,
                DQTYPE_THREAD_CURRENT, DispatcherQueueOptions, IMemoryBufferByteAccess,
            },
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, Interface, w},
};
use windows_numerics::{Vector2, Vector3, Vector4};

use crate::{
    Edge, INDEX,
    effects::{blur, factory, given, vivid},
    private::{self, Others},
    rim::{Colors, Rim, as_it_is},
};

const LEFT: i32 = 160;
const TOP: i32 = 160;
const WIDE: i32 = 1500;
const HIGH: i32 = 1000;
/// What Windows puts around a window that can be made larger, on the left, on the right and at the bottom.
const SIZE: (i32, i32) = (960, 660);

thread_local! {
    static BOARD: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

/// Where a point of the board is, as a color.
fn where_it_is(x: i32, y: i32) -> u32 {
    let part = |at: i32, whole: i32| (at * 255 / whole) as u32;
    part(x, WIDE) << 16 | part(y, HIGH) << 8 | 0x80
}

/// Something with strong colors, straight lines, circles and fine detail.
fn colorful(x: i32, y: i32) -> u32 {
    let (fx, fy) = (x as f32 / WIDE as f32, y as f32 / HIGH as f32);
    let mut color = [0.95 - 0.7 * fy, 0.35 + 0.4 * fx * (1. - fy), 0.45 + 0.5 * fy];
    for (cx, cy, r, paint) in [
        (0.2, 0.3, 0.17, [1., 0.8, 0.1]),
        (0.55, 0.62, 0.22, [0.05, 0.75, 0.6]),
        (0.86, 0.25, 0.14, [0.95, 0.15, 0.35]),
    ] {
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
    let byte = |part: f32| (part.clamp(0., 1.) * 255.) as u32;
    byte(color[0]) << 16 | byte(color[1]) << 8 | byte(color[2])
}

fn header() -> BITMAPINFO {
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: WIDE,
        biHeight: -HIGH,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    BITMAPINFO { bmiHeader: header, ..Default::default() }
}

unsafe extern "system" fn board(window: HWND, message: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let to = BeginPaint(window, &mut paint);
                BOARD.with_borrow(|board| {
                    let (wide, high) = (WIDE as u32, HIGH as u32);
                    let from = board.as_ptr().cast();
                    SetDIBitsToDevice(to, 0, 0, wide, high, 0, 0, 0, high, from, &header(), DIB_RGB_COLORS);
                });
                let _ = EndPaint(window, &paint);
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, a, b),
        }
    }
}

/// Has the frame that the windows of the app have: none at the top, and one that nobody sees on the other sides.
unsafe extern "system" fn frame(window: HWND, message: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_NCCALCSIZE && a.0 != 0 {
            let inside = &raw mut (*(b.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0];
            let top = (*inside).top;
            let result = DefWindowProcW(window, message, a, b);
            (*inside).top = top;
            return result;
        }
        DefWindowProcW(window, message, a, b)
    }
}

fn attribute(window: HWND, which: DWMWINDOWATTRIBUTE, value: u32) -> Result<()> {
    Ok(unsafe { DwmSetWindowAttribute(window, which, (&raw const value).cast(), 4)? })
}

fn open(is_board: bool, place: (i32, i32), size: (i32, i32)) -> Result<HWND> {
    unsafe {
        let class = if is_board { w!("glass-board") } else { w!("glass-window") };
        let style = if is_board { WS_POPUP } else { WS_OVERLAPPEDWINDOW };
        let extra = if is_board { WINDOW_EX_STYLE(0) } else { WS_EX_NOREDIRECTIONBITMAP };
        let extra = WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | extra;
        let (x, y) = (LEFT + place.0, TOP + place.1);
        let instance = Some(GetModuleHandleW(None)?.into());
        let name = w!("Test of glass");
        let window = CreateWindowExW(extra, class, name, style, x, y, size.0, size.1, None, None, instance, None)?;
        if !is_board {
            let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER;
            SetWindowPos(window, None, 0, 0, 0, 0, flags)?;
            attribute(window, DWMWA_BORDER_COLOR, 0xffff_fffe)?;
        }
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        Ok(window)
    }
}

fn work() {
    let mut message = MSG::default();
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn wait(millis: u64) {
    let until = Instant::now() + Duration::from_millis(millis);
    while Instant::now() < until {
        work();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn paint(window: HWND, color: impl Fn(i32, i32) -> u32) {
    BOARD.set((0..WIDE * HIGH).map(|at| color(at % WIDE, at / WIDE)).collect());
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
    }
    wait(250);
}

/// What the screen shows where the board is.
fn seen() -> Result<Vec<u32>> {
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, WIDE, HIGH);
        let before = SelectObject(memory, bitmap.into());
        let copied = BitBlt(memory, 0, 0, WIDE, HIGH, Some(screen), LEFT, TOP, SRCCOPY);
        SelectObject(memory, before);
        let mut pixels = vec![0u32; (WIDE * HIGH) as usize];
        let to = Some(pixels.as_mut_ptr().cast());
        GetDIBits(memory, bitmap, 0, HIGH as u32, to, &mut header(), DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        copied?;
        Ok(pixels)
    }
}

fn save(folder: &Path, name: &str) -> Result<Vec<u32>> {
    unsafe { DwmFlush()? };
    let pixels = seen()?;
    // A picture that everything can open without another library here.
    let mut bytes = Vec::with_capacity(pixels.len() * 3 + 54);
    let row = (WIDE as usize * 3).next_multiple_of(4);
    bytes.extend(b"BM");
    bytes.extend((54 + row as u32 * HIGH as u32).to_le_bytes());
    bytes.extend([0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0]);
    bytes.extend(WIDE.to_le_bytes());
    bytes.extend((-HIGH).to_le_bytes());
    bytes.extend([1, 0, 24, 0]);
    bytes.extend([0; 24]);
    for line in pixels.chunks(WIDE as usize) {
        let end = bytes.len() + row;
        bytes.extend(line.iter().flat_map(|pixel| pixel.to_le_bytes().into_iter().take(3)));
        bytes.resize(end, 0);
    }
    std::fs::write(folder.join(format!("{name}.bmp")), bytes)?;
    println!("saved {name}");
    Ok(pixels)
}

const RADIUS: f32 = 30.;

fn edge() -> Edge {
    Edge { width: 18., height: 20., base: 12., apart: 0.06, shine: 0., sky: 0. }.times(1.5)
}

/// What dwm.exe takes of the graphics card and the processor.
struct Meter {
    query: PDH_HQUERY,
    gpu: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
    cpu: PDH_HCOUNTER,
    process: String,
}

impl Meter {
    fn new() -> Result<Self> {
        unsafe {
            let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
            let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut process = None;
            let mut more = Process32FirstW(all, &mut entry);
            while more.is_ok() {
                if String::from_utf16_lossy(&entry.szExeFile).trim_end_matches('\0') == "dwm.exe" {
                    process = Some(entry.th32ProcessID);
                }
                more = Process32NextW(all, &mut entry);
            }
            let process = format!("pid_{}_", process.context("no dwm.exe")?);
            let mut query = PDH_HQUERY::default();
            anyhow::ensure!(PdhOpenQueryW(None, 0, &mut query) == 0, "no counters");
            let counter = |path| {
                let mut counter = PDH_HCOUNTER::default();
                let result = PdhAddEnglishCounterW(query, path, 0, &mut counter);
                anyhow::ensure!(result == 0, "no counter: {result:x}");
                Ok(counter)
            };
            Ok(Self {
                gpu: counter(w!("\\GPU Engine(*engtype_3D)\\Utilization Percentage"))?,
                memory: counter(w!("\\GPU Process Memory(*)\\Dedicated Usage"))?,
                cpu: counter(w!("\\Process(dwm*)\\% Processor Time"))?,
                query,
                process,
            })
        }
    }

    fn begin(&self) {
        unsafe { PdhCollectQueryData(self.query) };
    }

    /// 3D in %, memory in MB, and the processor in % of one core, since `begin`.
    fn end(&self) -> [f64; 3] {
        unsafe { PdhCollectQueryData(self.query) };
        let sum = |counter, only: &str| unsafe {
            let (mut size, mut count) = (0, 0);
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
            let mut bytes = vec![0_u64; size as usize / 8 + 1];
            let items = bytes.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) != 0 {
                return f64::NAN;
            }
            let items = std::slice::from_raw_parts(items, count as usize);
            let ours = items.iter().filter(|item| item.szName.to_string().is_ok_and(|name| name.contains(only)));
            ours.map(|item| item.FmtValue.Anonymous.doubleValue).sum()
        };
        [sum(self.gpu, &self.process), sum(self.memory, &self.process) / 1e6, sum(self.cpu, "dwm")]
    }
}

/// Everything that a way needs.
struct Stage {
    window: HWND,
    compositor: Compositor,
    device: IDCompositionDesktopDevice,
    root: ContainerVisual,
    others: Others,
    at: Vector2,
    size: Vector2,
    _target: DesktopWindowTarget,
    _queue: DispatcherQueueController,
}

impl Stage {
    fn new(window: HWND) -> Result<Self> {
        unsafe {
            let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })?;
            let mut device = None;
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            let module = HMODULE::default();
            let kind = D3D_DRIVER_TYPE_HARDWARE;
            D3D11CreateDevice(None, kind, module, flags, None, D3D11_SDK_VERSION, Some(&mut device), None, None)?;
            let device: IDXGIDevice = device.context("no device")?.cast()?;
            let (compositor, device) = private::compositor(&D2D1CreateDevice(&device, None)?)?;
            let interop: ICompositorDesktopInterop = compositor.cast()?;
            let target = interop.CreateDesktopWindowTarget(window, false)?;
            let root = compositor.CreateContainerVisual()?;
            root.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
            target.SetRoot(&root)?;
            let (wide, high) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let area = RECT { left: 0, top: 0, right: wide, bottom: high };
            let next = |window: &HWND| GetWindow(*window, GW_HWNDPREV).ok();
            let without = std::iter::successors(Some(window), next).take(256).collect();
            let others = Others::new(window, &device, area, without)?;
            let mut inside = RECT::default();
            let mut at = POINT::default();
            GetClientRect(window, &mut inside)?;
            let _ = ClientToScreen(window, &mut at);
            Ok(Self {
                window,
                compositor,
                device,
                root,
                others,
                at: Vector2 { X: at.x as f32, Y: at.y as f32 },
                size: Vector2 { X: inside.right as f32, Y: inside.bottom as f32 },
                _target: target,
                _queue: queue,
            })
        }
    }

    /// What is behind the window, and this many pixels around it.
    fn screen(&self, margin: f32) -> Result<CompositionVisualSurface> {
        let screen = self.compositor.CreateVisualSurface()?;
        screen.SetSourceVisual(&self.others.visual)?;
        screen.SetSourceOffset(Vector2 { X: self.at.X - margin, Y: self.at.Y - margin })?;
        screen.SetSourceSize(Vector2 { X: self.size.X + 2. * margin, Y: self.size.Y + 2. * margin })?;
        Ok(screen)
    }

    fn sprite(&self, brush: &windows::UI::Composition::CompositionBrush, margin: f32) -> Result<ContainerVisual> {
        let sprite = self.compositor.CreateSpriteVisual()?;
        sprite.SetOffset(Vector3 { X: -margin, Y: -margin, Z: 0. })?;
        sprite.SetSize(Vector2 { X: self.size.X + 2. * margin, Y: self.size.Y + 2. * margin })?;
        sprite.SetBrush(brush)?;
        let around = self.compositor.CreateContainerVisual()?;
        around.SetSize(self.size)?;
        around.Children()?.InsertAtTop(&sprite)?;
        Ok(around)
    }

    fn softened(&self, by: f32, vividly: f32) -> Result<ContainerVisual> {
        let margin = (by * 3.).ceil();
        let effect = blur("Blur", by, vivid("Vivid", vividly, given("Screen")));
        let brush = factory(&self.compositor, &effect)?.CreateBrush()?;
        brush.SetSourceParameter(&HSTRING::from("Screen"), &as_it_is(&self.compositor, &self.screen(margin)?)?)?;
        self.sprite(&brush.cast()?, margin)
    }

    fn mesh(&self, points: &[Point], triangles: &[[u16; 3]]) -> Result<SceneMesh> {
        let mesh = SceneMesh::Create(&self.compositor)?;
        mesh.SetPrimitiveTopology(DirectXPrimitiveTopology::TriangleList)?;
        // In a scene, up is where the numbers get larger.
        let place: Vec<[f32; 3]> = points.iter().map(|point| [point.at[0], -point.at[1], 0.]).collect();
        let normal = vec![[0_f32, 0., 1.]; points.len()];
        let from: Vec<[f32; 2]> = points.iter().map(|point| point.from).collect();
        let float3 = DirectXPixelFormat::R32G32B32Float;
        mesh.FillMeshAttribute(SceneAttributeSemantic::Vertex, float3, &memory(bytemuck::cast_slice(&place))?)?;
        mesh.FillMeshAttribute(SceneAttributeSemantic::Normal, float3, &memory(bytemuck::cast_slice(&normal))?)?;
        let float2 = DirectXPixelFormat::R32G32Float;
        mesh.FillMeshAttribute(SceneAttributeSemantic::TexCoord0, float2, &memory(bytemuck::cast_slice(&from))?)?;
        let short = DirectXPixelFormat::R16UInt;
        mesh.FillMeshAttribute(SceneAttributeSemantic::Index, short, &memory(bytemuck::cast_slice(triangles))?)?;
        Ok(mesh)
    }

    fn material(
        &self,
        surface: &ICompositionSurface,
        input: Input,
        factor: [f32; 3],
        adds: bool,
    ) -> Result<SceneMetallicRoughnessMaterial> {
        let material = SceneMetallicRoughnessMaterial::Create(&self.compositor)?;
        let picture = SceneSurfaceMaterialInput::Create(&self.compositor)?;
        picture.SetSurface(surface)?;
        picture.SetBitmapInterpolationMode(CompositionBitmapInterpolationMode::Linear)?;
        picture.SetWrappingUMode(SceneWrappingMode::ClampToEdge)?;
        picture.SetWrappingVMode(SceneWrappingMode::ClampToEdge)?;
        material.SetIsDoubleSided(true)?;
        material.SetMetallicFactor(0.)?;
        material.SetRoughnessFactor(1.)?;
        let [x, y, z] = factor;
        match input {
            Input::Emissive => {
                material.SetBaseColorFactor(Vector4 { X: 0., Y: 0., Z: 0., W: if adds { 0. } else { 1. } })?;
                material.SetEmissiveInput(&picture)?;
                material.SetEmissiveFactor(Vector3 { X: x, Y: y, Z: z })?;
            }
            Input::Base => {
                material.SetBaseColorInput(&picture)?;
                material.SetBaseColorFactor(Vector4 { X: x, Y: y, Z: z, W: 1. })?;
            }
        }
        material.SetAlphaMode(if adds { SceneAlphaMode::Blend } else { SceneAlphaMode::Opaque })?;
        Ok(material)
    }

    fn scene(&self, parts: Vec<(SceneMesh, SceneMetallicRoughnessMaterial)>) -> Result<SceneVisual> {
        let scene = SceneVisual::Create(&self.compositor)?;
        scene.SetSize(self.size)?;
        let root = SceneNode::Create(&self.compositor)?;
        for (index, (mesh, material)) in parts.into_iter().enumerate() {
            let node = SceneNode::Create(&self.compositor)?;
            node.Transform()?.SetTranslation(Vector3 { X: 0., Y: 0., Z: index as f32 * 0.25 })?;
            let part = SceneMeshRendererComponent::Create(&self.compositor)?;
            part.SetMesh(&mesh)?;
            part.SetMaterial(&material)?;
            let map = part.UVMappings()?;
            for name in ["EmissiveInput", "BaseColorInput"] {
                map.Insert(&HSTRING::from(name), SceneAttributeSemantic::TexCoord0)?;
            }
            node.Components()?.Append(&part)?;
            root.Children()?.Append(&node)?;
        }
        scene.SetRoot(&root)?;
        Ok(scene)
    }

    /// The bent edge as triangles, for light that the glass slows down this much. `flat` bends nothing.
    fn bent(&self, edge: &Edge, index: f32, flat: bool) -> (Vec<Point>, Vec<[u16; 3]>) {
        const ROWS: usize = 16;
        const TURNS: usize = 16;
        let Vector2 { X: wide, Y: high } = self.size;
        let corners = [
            (wide - RADIUS, high - RADIUS, 0.),
            (RADIUS, high - RADIUS, 1.),
            (RADIUS, RADIUS, 2.),
            (wide - RADIUS, RADIUS, 3.),
        ];
        let mut points = Vec::new();
        for (x, y, quarter) in corners {
            for turn in 0..=TURNS {
                let angle = (quarter + turn as f32 / TURNS as f32) * std::f32::consts::FRAC_PI_2;
                let (down, right) = angle.sin_cos();
                for row in 0..=ROWS {
                    // One pixel beyond the edge, which is cut off by a clip.
                    let far =
                        if row == 0 { -1. } else { edge.width * ((row - 1) as f32 / (ROWS - 1) as f32).powf(1.8) };
                    let bend = if flat { 0. } else { edge.bend(far.max(0.02), index) };
                    let from = RADIUS - far - bend;
                    points.push(Point {
                        at: [x + (RADIUS - far) * right, y + (RADIUS - far) * down],
                        from: [(x + from * right) / wide, (y + from * down) / high],
                    });
                }
            }
        }
        let around = 4 * (TURNS + 1);
        let mut triangles = Vec::new();
        for turn in 0..around {
            for row in 0..ROWS {
                let point = |turn: usize, row: usize| ((turn % around) * (ROWS + 1) + row) as u16;
                let [a, b, c, d] =
                    [point(turn, row), point(turn + 1, row), point(turn, row + 1), point(turn + 1, row + 1)];
                triangles.extend([[a, b, c], [b, d, c]]);
            }
        }
        (points, triangles)
    }

    fn show(&self, all: Option<&Visual>) -> Result<()> {
        let children = self.root.Children()?;
        children.RemoveAll()?;
        if let Some(all) = all {
            children.InsertAtTop(all)?;
        }
        unsafe { self.device.Commit()? };
        Ok(())
    }

    fn cut(&self, all: &ContainerVisual) -> Result<()> {
        let shape = self.compositor.CreateRoundedRectangleGeometry()?;
        shape.SetCornerRadius(Vector2 { X: RADIUS, Y: RADIUS })?;
        shape.SetSize(self.size)?;
        all.SetSize(self.size)?;
        all.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&shape)?)?;
        Ok(())
    }

    fn black(&self) -> Result<Visual> {
        let black = self.compositor.CreateSpriteVisual()?;
        black.SetSize(self.size)?;
        black.SetBrush(&self.compositor.CreateColorBrushWithColor(Color { A: 255, R: 0, G: 0, B: 0 })?)?;
        Ok(black.cast()?)
    }
}

#[derive(Clone, Copy)]
enum Input {
    Emissive,
    Base,
}

struct Point {
    at: [f32; 2],
    /// Where on the picture, from 0 to 1.
    from: [f32; 2],
}

fn memory(bytes: &[u8]) -> Result<MemoryBuffer> {
    let memory = MemoryBuffer::Create(bytes.len() as u32)?;
    let access: IMemoryBufferByteAccess = memory.CreateReference()?.cast()?;
    let (mut to, mut size) = (std::ptr::null_mut(), 0);
    unsafe {
        access.GetBuffer(&mut to, &mut size)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
    }
    Ok(memory)
}

/// How different the inside of the window is from what is behind it, for something that should not change it.
fn compare(stage: &Stage, name: &str) -> Result<()> {
    unsafe { DwmFlush()? };
    let seen = seen()?;
    let (left, top) = (stage.at.X as i32 - LEFT, stage.at.Y as i32 - TOP);
    let (wide, high) = (stage.size.X as i32, stage.size.Y as i32);
    BOARD.with_borrow(|board| {
        let (mut sum, mut most) = ([0_i64; 3], [0_i32; 3]);
        for y in top + 60..top + high - 60 {
            for x in left + 60..left + wide - 60 {
                let at = (y * WIDE + x) as usize;
                for (index, shift) in [16, 8, 0].into_iter().enumerate() {
                    let off = (seen[at] >> shift & 255) as i32 - (board[at] >> shift & 255) as i32;
                    sum[index] += off.abs() as i64;
                    most[index] = most[index].max(off.abs());
                }
            }
        }
        let count = ((wide - 120) * (high - 120)) as f64;
        println!("  {name}: off by {:.2?} on average, {most:?} at most", sum.map(|sum| sum as f64 / count));
        for (dx, dy) in [(0.2, 0.2), (0.5, 0.2), (0.8, 0.2), (0.2, 0.8), (0.5, 0.5), (0.8, 0.8)] {
            let at = ((top + (high as f32 * dy) as i32) * WIDE + left + (wide as f32 * dx) as i32) as usize;
            println!("    behind {:06x} seen {:06x}", board[at] & 0xffffff, seen[at] & 0xffffff);
        }
    });
    Ok(())
}

pub fn all() -> Result<()> {
    let folder = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let folder = Path::new(&folder);
    std::fs::create_dir_all(folder)?;
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        let instance = GetModuleHandleW(None)?.into();
        type Answers = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
        for (name, answers) in [(w!("glass-board"), board as Answers), (w!("glass-window"), frame as Answers)] {
            let class = WNDCLASSW {
                lpfnWndProc: Some(answers),
                hInstance: instance,
                lpszClassName: name,
                ..Default::default()
            };
            RegisterClassW(&class);
        }
    }
    let below = open(true, (0, 0), (WIDE, HIGH))?;
    paint(below, colorful);
    let window = open(false, (260, 150), SIZE)?;
    let stage = Stage::new(window)?;
    let meter = Meter::new()?;
    let compositor = &stage.compositor;
    let edge = edge();
    let clear = |margin: f32| stage.softened(1.5, 1.5).map(|visual| (visual, margin));

    // Whether a mesh takes a live picture, and what it does to its colors. Nothing is bent here.
    let whole = |index: usize| {
        let Vector2 { X: wide, Y: high } = stage.size;
        let sign = if index == 1 { -1. } else { 1. };
        let corner = |x: f32, y: f32| Point { at: [x * wide, y * high * sign], from: [x, y] };
        (vec![corner(0., 0.), corner(1., 0.), corner(0., 1.), corner(1., 1.)], vec![[0_u16, 1, 2], [1, 3, 2]])
    };
    for (index, input, name) in [
        (0, Input::Emissive, "flat-emissive"),
        (1, Input::Emissive, "flat-emissive-upside-down"),
        (0, Input::Base, "flat-base"),
    ] {
        let made = || -> Result<()> {
            paint(below, colorful);
            let (points, triangles) = whole(index);
            let material = stage.material(&stage.screen(0.)?.cast()?, input, [1.; 3], false)?;
            let scene = stage.scene(vec![(stage.mesh(&points, &triangles)?, material)])?;
            stage.show(Some(&scene.cast()?))?;
            wait(400);
            save(folder, name)?;
            compare(&stage, name)?;
            paint(below, where_it_is);
            compare(&stage, "on a gradient")?;
            Ok(())
        };
        if let Err(error) = made() {
            println!("{name} does not work: {error:?}");
        }
    }
    paint(below, colorful);

    let colors = Colors::new(compositor)?;
    let three = |adds: bool| -> Result<Vec<(SceneMesh, SceneMetallicRoughnessMaterial)>> {
        let screen: ICompositionSurface = stage.screen(0.)?.cast()?;
        let lights = [([1., 0., 0.], -0.5), ([0., 1., 0.], 0.), ([0., 0., 1.], 0.5)];
        lights
            .into_iter()
            .map(|(factor, spread)| {
                let (points, triangles) = stage.bent(&edge, INDEX + spread * edge.apart, false);
                let factor = if adds { factor } else { [1.; 3] };
                Ok((stage.mesh(&points, &triangles)?, stage.material(&screen, Input::Emissive, factor, adds)?))
            })
            .collect()
    };
    let only_parts = |sides: bool, edge_blur: bool| -> Result<Visual> {
        let behind = if edge_blur {
            clear(0.)?.0
        } else {
            stage.sprite(&as_it_is(compositor, &stage.screen(0.)?)?.cast()?, 0.)?
        };
        let rim = Rim::new(compositor, &colors, &behind.cast()?, RADIUS, &edge)?;
        rim.fit(stage.size)?;
        let pieces: Vec<Visual> = rim.all.Children()?.into_iter().collect();
        let half = pieces.len() / 2;
        for piece in if sides { &pieces[half..] } else { &pieces[..half] } {
            rim.all.Children()?.Remove(piece)?;
        }
        KEPT.with_borrow_mut(|kept| kept.push((behind, rim)));
        KEPT.with_borrow(|kept| Ok(kept.last().context("nothing")?.1.all.cast()?))
    };

    type Way<'a> = (&'a str, Box<dyn Fn() -> Result<Option<Visual>> + 'a>);
    let ways: Vec<Way> = vec![
        ("nothing", Box::new(|| Ok(None))),
        (
            "one-picture",
            Box::new(|| {
                let brush = as_it_is(compositor, &stage.screen(0.)?)?;
                Ok(Some(stage.sprite(&brush.cast()?, 0.)?.cast()?))
            }),
        ),
        ("soft", Box::new(|| Ok(Some(stage.softened(30., 1.5)?.cast()?)))),
        (
            "soft-in-a-picture",
            Box::new(|| {
                let soft = stage.softened(30., 1.5)?;
                let picture = compositor.CreateVisualSurface()?;
                picture.SetSourceVisual(&soft)?;
                picture.SetSourceSize(stage.size)?;
                let shown = stage.sprite(&as_it_is(compositor, &picture)?.cast()?, 0.)?;
                HELD.with_borrow_mut(|held| held.push(soft));
                Ok(Some(shown.cast()?))
            }),
        ),
        (
            "soft-picture-nine-times",
            Box::new(|| {
                let soft = stage.softened(30., 1.5)?;
                let picture = compositor.CreateVisualSurface()?;
                picture.SetSourceVisual(&soft)?;
                picture.SetSourceSize(stage.size)?;
                let all = compositor.CreateContainerVisual()?;
                for at in 0..9 {
                    let sprite = compositor.CreateSpriteVisual()?;
                    let size = Vector2 { X: stage.size.X / 3., Y: stage.size.Y / 3. };
                    let (x, y) = ((at % 3) as f32 * size.X, (at / 3) as f32 * size.Y);
                    sprite.SetSize(size)?;
                    sprite.SetOffset(Vector3 { X: x, Y: y, Z: 0. })?;
                    let brush = as_it_is(compositor, &picture)?;
                    brush.SetOffset(Vector2 { X: -x, Y: -y })?;
                    sprite.SetBrush(&brush)?;
                    all.Children()?.InsertAtTop(&sprite)?;
                }
                HELD.with_borrow_mut(|held| held.push(soft));
                Ok(Some(all.cast()?))
            }),
        ),
        ("sides", Box::new(|| only_parts(true, true).map(Some))),
        ("sides-without-blur", Box::new(|| only_parts(true, false).map(Some))),
        ("corners", Box::new(|| only_parts(false, true).map(Some))),
        ("corners-without-blur", Box::new(|| only_parts(false, false).map(Some))),
        (
            "mesh-one-color",
            Box::new(|| {
                let all = compositor.CreateContainerVisual()?;
                stage.cut(&all)?;
                all.Children()?.InsertAtTop(&stage.scene(three(false)?.into_iter().skip(1).take(1).collect())?)?;
                Ok(Some(all.cast()?))
            }),
        ),
        (
            "mesh-adds",
            Box::new(|| {
                let all = compositor.CreateContainerVisual()?;
                stage.cut(&all)?;
                all.Children()?.InsertAtTop(&stage.black()?)?;
                all.Children()?.InsertAtTop(&stage.scene(three(true)?)?)?;
                Ok(Some(all.cast()?))
            }),
        ),
        (
            "mesh-three-pictures",
            Box::new(|| {
                let all = compositor.CreateContainerVisual()?;
                stage.cut(&all)?;
                let brush = colors.effect().CreateBrush()?;
                for (part, name) in three(false)?.into_iter().zip(["Red", "Green", "Blue"]) {
                    let around = compositor.CreateContainerVisual()?;
                    around.SetSize(stage.size)?;
                    around.Children()?.InsertAtTop(&stage.scene(vec![part])?)?;
                    let picture = compositor.CreateVisualSurface()?;
                    picture.SetSourceVisual(&around)?;
                    picture.SetSourceSize(stage.size)?;
                    brush.SetSourceParameter(&HSTRING::from(name), &as_it_is(compositor, &picture)?)?;
                    HELD.with_borrow_mut(|held| held.push(around));
                }
                all.Children()?.InsertAtTop(&stage.sprite(&brush.cast()?, 0.)?)?;
                Ok(Some(all.cast()?))
            }),
        ),
        (
            "mesh-and-soft",
            Box::new(|| {
                let all = compositor.CreateContainerVisual()?;
                stage.cut(&all)?;
                all.Children()?.InsertAtTop(&stage.softened(30., 1.5)?)?;
                all.Children()?.InsertAtTop(&stage.scene(three(false)?.into_iter().skip(1).take(1).collect())?)?;
                Ok(Some(all.cast()?))
            }),
        ),
        (
            "seen-again-60-times",
            Box::new(|| {
                let source = compositor.CreateContainerVisual()?;
                source.Children()?.InsertAtTop(&stage.others.visual)?;
                let all = compositor.CreateContainerVisual()?;
                for at in 0..60 {
                    let line = compositor.CreateContainerVisual()?;
                    line.SetSize(Vector2 { X: stage.size.X, Y: 4. })?;
                    line.SetOffset(Vector3 { X: 0., Y: at as f32 * 10., Z: 0. })?;
                    line.SetClip(&compositor.CreateInsetClip()?)?;
                    let again = compositor.CreateRedirectVisualWithSourceVisual(&source)?;
                    again.SetSize(Vector2 { X: 3840., Y: 2160. })?;
                    again.SetOffset(Vector3 { X: -stage.at.X, Y: -stage.at.Y - at as f32 * 10., Z: 0. })?;
                    line.Children()?.InsertAtTop(&again)?;
                    all.Children()?.InsertAtTop(&line)?;
                }
                HELD.with_borrow_mut(|held| held.push(source));
                Ok(Some(all.cast()?))
            }),
        ),
    ];
    println!("way: frames per second, 3D of dwm.exe in %, its graphics memory in MB, its processor in % of a core");
    // A second argument shows only the ways that have it in their name.
    let only = std::env::args().nth(2).unwrap_or_default();
    for (index, (name, make)) in ways.iter().enumerate().filter(|(_, (name, _))| name.contains(&only)) {
        let made = || -> Result<()> {
            stage.show(None)?;
            HELD.take();
            KEPT.take();
            wait(300);
            let began = Instant::now();
            let visual = make()?;
            stage.show(visual.as_ref())?;
            let took = began.elapsed();
            wait(500);
            save(folder, &format!("{index:02}-{name}"))?;
            meter.begin();
            let began = Instant::now();
            let mut frames = 0;
            while began.elapsed() < Duration::from_millis(2500) {
                unsafe {
                    let _ = InvalidateRect(Some(below), None, false);
                    work();
                    let _ = DwmFlush();
                }
                frames += 1;
            }
            let speed = frames as f32 / began.elapsed().as_secs_f32();
            let [gpu, memory, cpu] = meter.end();
            println!("{name}: {speed:.0} per second, {gpu:.1} %, {memory:.0} MB, {cpu:.0} %, made in {took:?}");
            Ok(())
        };
        if let Err(error) = made() {
            println!("{name} does not work: {error:?}");
        }
    }
    Ok(())
}

thread_local! {
    static KEPT: RefCell<Vec<(ContainerVisual, Rim)>> = const { RefCell::new(Vec::new()) };
    static HELD: RefCell<Vec<ContainerVisual>> = const { RefCell::new(Vec::new()) };
}
