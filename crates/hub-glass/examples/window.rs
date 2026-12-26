//! Shows a window of glass over a board with strong colors for a few seconds on Windows, moves it around, and saves
//! pictures of that part of the screen. It says how well the glass keeps up with the window, and what it costs.
//!
//! ```sh
//! cargo run --release -p hub-glass --example window -- <folder>
//! ```

#[cfg(not(windows))]
fn main() {
    eprintln!("Only Windows shows what is behind a window.");
}

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    shows::all()
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod shows {
    use std::{
        cell::RefCell,
        path::Path,
        time::{Duration, Instant},
    };

    use anyhow::{Context, Result};
    use hub_glass::{
        Through,
        screen::{Look, ScreenGlass},
    };
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
            Graphics::{
                Dwm::{
                    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
                    DWMWINDOWATTRIBUTE, DwmFlush, DwmSetWindowAttribute,
                },
                Gdi::*,
            },
            System::{Diagnostics::ToolHelp::*, LibraryLoader::GetModuleHandleW, Performance::*},
            UI::{
                HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
                WindowsAndMessaging::*,
            },
        },
        core::w,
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
        unsafe { DwmSetWindowAttribute(window, which, (&raw const value).cast(), 4)? };
        Ok(())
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

    fn look() -> Look {
        // As on a screen with 1.5 pixels for each unit.
        Look {
            radius: 25.5,
            blur: 75.,
            through: Through { light: 0.45, color: [2.1, 0.9, 2.3], toward: 0.12 },
            is_dark: false,
            shadow: 1.,
        }
    }

    /// The part of the window that is seen, on the board.
    fn inside(window: HWND) -> RECT {
        let mut size = RECT::default();
        let mut at = Default::default();
        unsafe {
            let _ = GetClientRect(window, &mut size);
            let _ = ClientToScreen(window, &mut at);
        }
        let (left, top) = (at.x - LEFT, at.y - TOP);
        RECT { left, top, right: left + size.right, bottom: top + size.bottom }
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
        let began = Instant::now();
        let glass = ScreenGlass::new(window, look())?;
        println!("the first glass was there after {:?}", began.elapsed());
        wait(500);
        save(folder, "1-glass")?;

        let began = Instant::now();
        glass.change(Look { radius: 0., ..look() })?;
        glass.only(&[RECT { left: 0, top: 0, right: 348, bottom: SIZE.1 }])?;
        wait(200);
        save(folder, "1-sidebar")?;
        glass.only(&[])?;
        glass.change(look())?;
        println!("changing it twice took {:?}", began.elapsed());

        // The glass has to be there in every frame, also while its parts change. The board is brighter than what the glass
        // makes of white.
        paint(below, |_, _| 0xffffff);
        let RECT { left, top, .. } = inside(window);
        let point = |pixels: &[u32]| pixels[((top + 200) * WIDE + left + 200) as usize] & 255;
        let calm = point(&seen()?);
        let sidebar = RECT { left: 0, top: 0, right: 348, bottom: SIZE.1 };
        let mut flashes = 0;
        for step in 0..40 {
            glass.only(&[sidebar][..(step + 1) % 2])?;
            work();
            unsafe { DwmFlush()? };
            flashes += i32::from(point(&seen()?).abs_diff(calm) > 2);
        }
        println!(
            "white is {calm} through the glass, and it was something else in {flashes} of 40 frames with other parts"
        );
        anyhow::ensure!(calm < 250, "the glass is empty");

        // How dark the shadow is that Windows draws, and what it does at the corners.
        paint(below, |_, _| 0xffffff);
        let shown = [
            ("2-in-use", 2, true, false),
            ("2-not-in-use", 2, false, false),
            ("2-dark-in-use", 2, true, true),
            ("2-dark-not-in-use", 2, false, true),
            ("3-square", 1, false, false),
        ];
        for (name, corners, in_use, is_dark) in shown {
            attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(is_dark))?;
            attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, corners)?;
            unsafe {
                let _ = SetForegroundWindow(if in_use { window } else { below });
                // The board must not be in front of it.
                SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)?;
            }
            glass.change(Look { shadow: if in_use { 1. } else { 0.77 }, is_dark, ..look() })?;
            wait(400);
            println!("{name}: really {}", unsafe { GetForegroundWindow() } == window);
            let pixels = save(folder, name)?;
            let RECT { left, top, right, bottom } = inside(window);
            let at = |x: i32, y: i32| pixels[(y * WIDE + x) as usize] & 255;
            let (middle, half) = ((left + right) / 2, (top + bottom) / 2);
            let steps = [1, 2, 4, 8, 12, 16, 24, 32, 48];
            println!("  above {:?}", steps.map(|far| at(middle, top - far)));
            println!("  below {:?}", steps.map(|far| at(middle, bottom - 1 + far)));
            println!("  left {:?}", steps.map(|far| at(left - far, half)));
            println!("  corner upper left, outward {:?}", steps.map(|far| at(left + 8 - far, top + 8 - far)));
            println!("  corner lower right, outward {:?}", steps.map(|far| at(right - 9 + far, bottom - 9 + far)));
        }

        // How well it keeps up. Each point of the board says where it is, and the blur leaves that as it is. Other
        // colors would say another place.
        glass.change(Look { through: Through::WHOLE, ..look() })?;
        paint(below, where_it_is);
        let mut worst = [0_i32; 2];
        let mut late = 0;
        for step in 0..90 {
            let turn = step as f32 / 90. * std::f32::consts::TAU;
            let (x, y) = (260. + 200. * turn.sin(), 150. + 120. * (2. * turn).sin());
            let flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER;
            unsafe { SetWindowPos(window, None, LEFT + x as i32, TOP + y as i32, 0, 0, flags)? };
            work();
            unsafe { DwmFlush()? };
            let pixels = seen()?;
            // The upper left corner of the window is where the colors have an edge, but only the difference counts: what
            // the glass shows in its middle, and what is really there.
            let RECT { left, top, right, bottom } = inside(window);
            let (middle, half) = ((left + right) / 2, (top + bottom) / 2);
            let shown = pixels[(half * WIDE + middle) as usize];
            let real = where_it_is(middle, half);
            let part = |color: u32, shift: u32| (color >> shift & 255) as i32;
            let off = [part(shown, 16) - part(real, 16), part(shown, 8) - part(real, 8)];
            late += i32::from(off.iter().any(|off| off.abs() > 2));
            worst = [worst[0].max(off[0].abs()), worst[1].max(off[1].abs())];
        }
        let [x, y] = [worst[0] * WIDE / 255, worst[1] * HIGH / 255];
        println!(
            "moved 90 times, {late} times it was not there yet, at most {x} by {y} pixels off (1 step is 6 and 4)"
        );

        // What it costs while something moves behind it, compared with no glass.
        let meter = Meter::new()?;
        let busy = |what: &str| {
            meter.begin();
            let until = Instant::now() + Duration::from_secs(4);
            let mut frames = 0;
            while Instant::now() < until {
                unsafe {
                    let _ = InvalidateRect(Some(below), None, false);
                    work();
                    let _ = DwmFlush();
                }
                frames += 1;
            }
            let [gpu, memory, cpu] = meter.end();
            println!(
                "{what}: {frames} frames in 4 s, dwm.exe takes {gpu:.1} % of 3D, {memory:.0} MB there, {cpu:.0} % of a core"
            );
        };
        glass.change(look())?;
        paint(below, colorful);
        busy("all of it glass");
        glass.only(&[RECT { left: 0, top: 0, right: 348, bottom: SIZE.1 }])?;
        busy("a sidebar of glass");
        glass.only(&[])?;
        let mut size = SIZE;
        let began = Instant::now();
        for step in 0..60 {
            size = (SIZE.0 + step * 3, SIZE.1 + step * 2);
            let flags = SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER;
            unsafe { SetWindowPos(window, None, 0, 0, size.0, size.1, flags)? };
            work();
            unsafe { DwmFlush()? };
        }
        println!("60 other sizes, up to {size:?}, took {:?}", began.elapsed());
        save(folder, "4-moved")?;
        drop(glass);
        busy("without glass");
        save(folder, "5-no-glass")?;
        unsafe {
            DestroyWindow(window)?;
            DestroyWindow(below)?;
        }
        work();
        println!("done");
        Ok(())
    }
}
