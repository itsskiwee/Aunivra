//! Framebuffer text console.
//!
//! A plain terminal: an 8x16 bitmap font, light grey text on black, lines
//! written top to bottom, scrolling when the screen is full.
//!
//! The console never reads back from the framebuffer (video memory reads are
//! very slow). It keeps the characters on screen in a small text buffer and
//! redraws from that when it scrolls.

use crate::{
    firmware_mapping::Window,
    page_allocator::{PHYSICAL_ADDRESS_LIMIT, PageAllocator},
    paging,
};
use aunivra_boot_protocol::{BootInfo, FramebufferFormat};
use core::fmt::{self, Write};
use core::ptr;

/// Standard VGA 8x16 font, code page 437 (256 glyphs, 16 bytes each).
/// Taken from the SeaBIOS VGA BIOS fonts, which are public domain.
static FONT: &[u8; 4096] = include_bytes!("font8x16.bin");
const GLYPH_WIDTH: usize = 8;
const GLYPH_HEIGHT: usize = 16;

const BUFFER_WIDTH: usize = 1024;
const BUFFER_HEIGHT: usize = 768;
const MAX_BUFFER_PIXELS: usize = BUFFER_WIDTH * BUFFER_HEIGHT;
const MAX_BACK_BUFFER_PAGES: usize = MAX_BUFFER_PIXELS * core::mem::size_of::<u32>() / 4096;
const PAGE_SIZE: usize = 4096;

/// Largest text grid kept in memory: 1600x1200 at 8x16 cells.
const MAX_COLUMNS: usize = 200;
const MAX_ROWS: usize = 75;

const FOREGROUND: Rgb = Rgb(0xaa, 0xaa, 0xaa);
const BACKGROUND: Rgb = Rgb(0x00, 0x00, 0x00);

static mut CONSOLE: Option<Console> = None;
static mut BACK_BUFFER_BYTES: u64 = 0;
/// Characters currently on screen, used to redraw when scrolling. Kept out
/// of `Console` so it lives in .bss rather than on the 32 KiB kernel stack.
static mut TEXT: [[u8; MAX_COLUMNS]; MAX_ROWS] = [[0; MAX_COLUMNS]; MAX_ROWS];

/// Set up the console from the loader's framebuffer description and print the
/// boot banner. Returns false when there is no usable framebuffer.
pub fn initialize(info: &BootInfo, root_physical: u64, allocator: &mut PageAllocator) -> bool {
    // SAFETY: the loader maps the described framebuffer at
    // `framebuffer_virtual_base` and nothing else writes to it.
    let Some(screen) = (unsafe { Screen::from_boot_info(info) }) else {
        return false;
    };
    let Some(back_buffer_base) = info
        .framebuffer_virtual_base
        .checked_add(info.framebuffer_size)
        .and_then(|end| end.checked_add(PAGE_SIZE as u64 - 1))
        .map(|end| end & !(PAGE_SIZE as u64 - 1))
        .and_then(|base| usize::try_from(base).ok())
    else {
        return false;
    };
    let buffer_pixels = screen.width.checked_mul(screen.height).unwrap_or(0);
    let buffer_bytes = buffer_pixels
        .checked_mul(core::mem::size_of::<u32>())
        .unwrap_or(0);
    let buffer_pages = buffer_bytes.div_ceil(PAGE_SIZE);
    if buffer_pages == 0
        || back_buffer_base
            .checked_add(buffer_pages * PAGE_SIZE)
            .is_none()
    {
        return false;
    }
    let Some(mut window) = Window::install(root_physical) else {
        return false;
    };
    // Reserve the whole surface before installing any mappings. If RAM is
    // short, release the partial reservation and keep the serial-only path.
    let mut back_buffer_pages = [0u64; MAX_BACK_BUFFER_PAGES];
    for index in 0..buffer_pages {
        let Some(physical) = allocator.allocate_page(PHYSICAL_ADDRESS_LIMIT) else {
            for page in &back_buffer_pages[..index] {
                let _ = allocator.free_page(*page);
            }
            window.remove();
            return false;
        };
        back_buffer_pages[index] = physical;
    }
    for index in 0..buffer_pages {
        let physical = back_buffer_pages[index];
        let Some(virtual_address) = back_buffer_base.checked_add(index * PAGE_SIZE) else {
            rollback_back_buffer(
                root_physical,
                back_buffer_base,
                index,
                buffer_pages,
                &back_buffer_pages,
                allocator,
                &mut window,
            );
            window.remove();
            return false;
        };
        if paging::map_writable_page(
            root_physical,
            virtual_address,
            physical,
            allocator,
            &mut window,
        )
        .is_err()
        {
            rollback_back_buffer(
                root_physical,
                back_buffer_base,
                index,
                buffer_pages,
                &back_buffer_pages,
                allocator,
                &mut window,
            );
            window.remove();
            return false;
        }
    }
    window.remove();
    let mut screen = screen;
    screen.back_buffer = back_buffer_base as *mut u32;
    let (width, height) = (screen.width, screen.height);
    screen.fill_rect(0, 0, width, height, BACKGROUND);
    screen.present();
    let console = Console::new(screen);
    // SAFETY: the kernel is single-threaded with interrupts disabled, so there
    // is no concurrent access to the console.
    unsafe {
        *ptr::addr_of_mut!(BACK_BUFFER_BYTES) = (buffer_pages * PAGE_SIZE) as u64;
        *ptr::addr_of_mut!(CONSOLE) = Some(console);
    };

    let arch = if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else {
        "i686"
    };
    print(format_args!(
        "Aunivra {} ({})\n",
        env!("CARGO_PKG_VERSION"),
        arch
    ));
    print(format_args!(
        "Framebuffer: {}x{}, {} bpp, buffer {} pages\n",
        info.framebuffer_width,
        info.framebuffer_height,
        bytes_per_pixel(info.framebuffer_format).unwrap_or(0) * 8,
        buffer_pages
    ));
    print(format_args!("Boot complete.\n"));
    true
}

pub fn back_buffer_bytes() -> u64 {
    // SAFETY: initialized once before the console is used.
    unsafe { core::ptr::addr_of!(BACK_BUFFER_BYTES).read_volatile() }
}

fn rollback_back_buffer(
    root_physical: u64,
    virtual_base: usize,
    mapped_pages: usize,
    total_pages: usize,
    physical_pages: &[u64; MAX_BACK_BUFFER_PAGES],
    allocator: &mut PageAllocator,
    window: &mut Window,
) {
    for (index, &physical_page) in physical_pages.iter().enumerate().take(total_pages) {
        if index >= mapped_pages
            || paging::unmap_page(root_physical, virtual_base + index * PAGE_SIZE, window)
        {
            let _ = allocator.free_page(physical_page);
        }
    }
}

/// Check byte packing for all 24/32-bit RGB and BGR layouts supported by the
/// framebuffer handoff. This is also used by the graphics boot fixture.
pub fn pixel_format_self_check() -> bool {
    let sample = Rgb(0x12, 0x34, 0x56);
    [
        (FramebufferFormat::Rgbx8888, 4, true, [0x12, 0x34, 0x56]),
        (FramebufferFormat::Bgrx8888, 4, false, [0x56, 0x34, 0x12]),
        (FramebufferFormat::Rgb888, 3, true, [0x12, 0x34, 0x56]),
        (FramebufferFormat::Bgr888, 3, false, [0x56, 0x34, 0x12]),
    ]
    .into_iter()
    .all(|(format, bpp, red_first, expected)| {
        pixel_layout(format as u32) == Some((bpp, red_first))
            && encode_pixel(sample, red_first) == expected
    })
}

#[cfg(feature = "test-graphics")]
pub fn draw_graphics_fixture() -> bool {
    fill_rect(900, 0, 32, 16, Color(255, 0, 0));
    fill_rect(932, 0, 32, 16, Color(0, 255, 0));
    put_pixel(964, 0, Color(0, 0, 255));
    let bitmap_ok = draw_bitmap(
        900,
        16,
        8,
        1,
        &[0b1010_1010],
        Color(255, 255, 255),
        Color(0, 0, 0),
    );
    let rejects_short_bitmap =
        !draw_bitmap(900, 16, 8, 1, &[], Color(255, 255, 255), Color(0, 0, 0));
    fill_rect(1020, 764, 32, 32, Color(255, 255, 0));
    bitmap_ok && rejects_short_bitmap && pixel_format_self_check()
}

/// Write formatted text to the console. Does nothing before `initialize`.
pub fn print(args: fmt::Arguments<'_>) {
    // SAFETY: only the foreground kernel context touches the console.
    if let Some(console) = unsafe { (*ptr::addr_of_mut!(CONSOLE)).as_mut() } {
        let _ = console.write_fmt(args);
    }
}

/// Erase the character immediately before the console cursor.
pub fn backspace() {
    // SAFETY: only the foreground kernel context touches the console.
    if let Some(console) = unsafe { (*ptr::addr_of_mut!(CONSOLE)).as_mut() } {
        console.backspace();
    }
}

/// Clear the framebuffer console and reset its text cursor.
pub fn clear_console() {
    with_console(|console| console.clear());
}

/// Redraw the text grid from RAM, replacing any temporary graphical overlay.
pub fn redraw_console() {
    with_console(|console| console.redraw());
}

/// Return the active framebuffer dimensions, or `(0, 0)` before initialization.
pub fn dimensions() -> (usize, usize) {
    // SAFETY: initialization precedes all shell and UI calls.
    unsafe {
        (*ptr::addr_of!(CONSOLE))
            .as_ref()
            .map_or((0, 0), |console| {
                (console.screen.width, console.screen.height)
            })
    }
}

/// Draw short ASCII text at a pixel position without changing terminal state.
pub fn draw_text_at(x: usize, y: usize, text: &str) {
    with_console(|console| {
        let first_column = x / GLYPH_WIDTH;
        let row = y / GLYPH_HEIGHT;
        for (column, byte) in (first_column..).zip(text.bytes()) {
            if column >= console.columns || row >= console.rows {
                break;
            }
            console
                .screen
                .draw_glyph(column, row, if byte.is_ascii() { byte } else { b'?' });
        }
    });
}

/// RGB color used by the pixel, rectangle, and bitmap drawing operations.
#[derive(Clone, Copy)]
pub struct Color(pub u8, pub u8, pub u8);

/// Draw one pixel into the RAM back buffer and present its dirty rectangle.
pub fn put_pixel(x: usize, y: usize, color: Color) {
    with_console(|console| {
        console
            .screen
            .put_pixel(x, y, Rgb(color.0, color.1, color.2));
        console.screen.present();
    });
}

/// Fill a clipped rectangle, then copy only the changed bounding rectangle
/// from the back buffer to the framebuffer.
pub fn fill_rect(x: usize, y: usize, width: usize, height: usize, color: Color) {
    with_console(|console| {
        console
            .screen
            .fill_rect(x, y, width, height, Rgb(color.0, color.1, color.2));
        console.screen.present();
    });
}

/// Draw a row-major, most-significant-bit-first monochrome bitmap. Each row
/// occupies `ceil(width / 8)` bytes; source pixels beyond the screen are
/// clipped and never affect the framebuffer outside its bounds.
pub fn draw_bitmap(
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    bitmap: &[u8],
    foreground: Color,
    background: Color,
) -> bool {
    let Some(row_bytes) = width.checked_add(7).map(|value| value / 8) else {
        return false;
    };
    let Some(required_bytes) = row_bytes.checked_mul(height) else {
        return false;
    };
    if width == 0 || height == 0 || bitmap.len() < required_bytes {
        return false;
    }
    let Some(console) = (unsafe { (*ptr::addr_of_mut!(CONSOLE)).as_mut() }) else {
        return false;
    };
    console.screen.draw_bitmap(
        x,
        y,
        width,
        height,
        bitmap,
        Rgb(foreground.0, foreground.1, foreground.2),
        Rgb(background.0, background.1, background.2),
    );
    console.screen.present();
    true
}

fn with_console(action: impl FnOnce(&mut Console)) {
    // SAFETY: rendering runs only in the foreground kernel context and the
    // interrupt handlers do not access the console.
    if let Some(console) = unsafe { (*ptr::addr_of_mut!(CONSOLE)).as_mut() } {
        action(console);
    }
}

#[derive(Clone, Copy)]
struct Rgb(u8, u8, u8);

fn bytes_per_pixel(format: u32) -> Option<usize> {
    pixel_layout(format).map(|(bytes_per_pixel, _)| bytes_per_pixel)
}

fn pixel_layout(format: u32) -> Option<(usize, bool)> {
    match format {
        f if f == FramebufferFormat::Rgbx8888 as u32 => Some((4, true)),
        f if f == FramebufferFormat::Bgrx8888 as u32 => Some((4, false)),
        f if f == FramebufferFormat::Rgb888 as u32 => Some((3, true)),
        f if f == FramebufferFormat::Bgr888 as u32 => Some((3, false)),
        _ => None,
    }
}

struct Screen {
    base: *mut u8,
    back_buffer: *mut u32,
    width: usize,
    height: usize,
    pitch: usize,
    bytes_per_pixel: usize,
    red_first: bool,
    dirty: Option<(usize, usize, usize, usize)>,
}

impl Screen {
    unsafe fn from_boot_info(info: &BootInfo) -> Option<Self> {
        let (bytes_per_pixel, red_first) = pixel_layout(info.framebuffer_format)?;
        let width = info.framebuffer_width as usize;
        let height = info.framebuffer_height as usize;
        let pitch = info.framebuffer_pitch as usize;
        let size = usize::try_from(info.framebuffer_size).ok()?;
        let base = usize::try_from(info.framebuffer_virtual_base).ok()?;
        base.checked_add(size)?;
        let required_pitch = width.checked_mul(bytes_per_pixel)?;
        let required_size = pitch.checked_mul(height)?;
        if base == 0
            || width < GLYPH_WIDTH
            || height < GLYPH_HEIGHT
            || pitch < required_pitch
            || required_size > size
        {
            return None;
        }
        Some(Self {
            base: base as *mut u8,
            back_buffer: ptr::null_mut(),
            width: width.min(BUFFER_WIDTH),
            height: height.min(BUFFER_HEIGHT),
            pitch,
            bytes_per_pixel,
            red_first,
            dirty: None,
        })
    }

    fn fill_rect(&mut self, x: usize, y: usize, width: usize, height: usize, color: Rgb) {
        let end_x = x.saturating_add(width).min(self.width);
        let end_y = y.saturating_add(height).min(self.height);
        for row in y..end_y {
            for column in x..end_x {
                self.put_pixel(column, row, color);
            }
        }
    }

    /// Draw one character cell at text position (`column`, `row`).
    fn draw_glyph(&mut self, column: usize, row: usize, byte: u8) {
        let byte = if byte == 0 { b' ' } else { byte };
        let x0 = column * GLYPH_WIDTH;
        let y0 = row * GLYPH_HEIGHT;
        self.draw_bitmap(
            x0,
            y0,
            GLYPH_WIDTH,
            GLYPH_HEIGHT,
            &FONT[byte as usize * GLYPH_HEIGHT..][..GLYPH_HEIGHT],
            FOREGROUND,
            BACKGROUND,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_bitmap(
        &mut self,
        x: usize,
        y: usize,
        width: usize,
        height: usize,
        bitmap: &[u8],
        fg: Rgb,
        bg: Rgb,
    ) {
        let row_bytes = width.div_ceil(8);
        let end_x = x.saturating_add(width).min(self.width);
        let end_y = y.saturating_add(height).min(self.height);
        for screen_y in y..end_y {
            let source_y = screen_y - y;
            for screen_x in x..end_x {
                let source_x = screen_x - x;
                let bits = bitmap[source_y * row_bytes + source_x / 8];
                let lit = bits & (0x80 >> (source_x % 8)) != 0;
                self.put_pixel(screen_x, screen_y, if lit { fg } else { bg });
            }
        }
    }

    fn put_pixel(&mut self, x: usize, y: usize, color: Rgb) {
        if x >= self.width || y >= self.height {
            return;
        }
        let index = y * self.width + x;
        // SAFETY: the caller installs a writable mapping for the fixed-size
        // back buffer before creating the console; this is the sole writer.
        unsafe { self.back_buffer.add(index).write(pack(color)) };
        self.mark_dirty(x, y);
    }

    fn mark_dirty(&mut self, x: usize, y: usize) {
        self.dirty = Some(match self.dirty {
            Some((left, top, right, bottom)) => {
                (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1))
            }
            None => (x, y, x + 1, y + 1),
        });
    }

    /// Flush the accumulated rectangle without reading any video memory.
    fn present(&mut self) {
        let Some((left, top, right, bottom)) = self.dirty.take() else {
            return;
        };
        for y in top..bottom {
            for x in left..right {
                // SAFETY: x/y are inside the clipped back-buffer surface.
                let packed = unsafe { self.back_buffer.add(y * self.width + x).read() };
                let color = Rgb((packed >> 16) as u8, (packed >> 8) as u8, packed as u8);
                let pixel = encode_pixel(color, self.red_first);
                let offset = y * self.pitch + x * self.bytes_per_pixel;
                // SAFETY: framebuffer geometry and pitch were validated at
                // setup, and these volatile writes stay within the pixel.
                unsafe {
                    let at = self.base.add(offset);
                    for (index, byte) in pixel.iter().take(self.bytes_per_pixel).enumerate() {
                        ptr::write_volatile(at.add(index), *byte);
                    }
                    if self.bytes_per_pixel == 4 {
                        ptr::write_volatile(at.add(3), 0);
                    }
                }
            }
        }
    }
}

fn pack(color: Rgb) -> u32 {
    (u32::from(color.0) << 16) | (u32::from(color.1) << 8) | u32::from(color.2)
}

fn encode_pixel(color: Rgb, red_first: bool) -> [u8; 3] {
    if red_first {
        [color.0, color.1, color.2]
    } else {
        [color.2, color.1, color.0]
    }
}

struct Console {
    screen: Screen,
    columns: usize,
    rows: usize,
    column: usize,
    row: usize,
}

impl Console {
    fn new(screen: Screen) -> Self {
        let columns = (screen.width / GLYPH_WIDTH).min(MAX_COLUMNS);
        let rows = (screen.height / GLYPH_HEIGHT).min(MAX_ROWS);
        Self {
            screen,
            columns,
            rows,
            column: 0,
            row: 0,
        }
    }

    fn text(&mut self) -> &mut [[u8; MAX_COLUMNS]; MAX_ROWS] {
        // SAFETY: only the single console instance touches TEXT, and the
        // interrupt handlers do not touch the console.
        unsafe { &mut *ptr::addr_of_mut!(TEXT) }
    }

    fn put_byte(&mut self, byte: u8) {
        match byte {
            b'\n' => self.new_line(),
            b'\r' => self.column = 0,
            byte => {
                if self.column >= self.columns {
                    self.new_line();
                }
                let (row, column) = (self.row, self.column);
                self.text()[row][column] = if byte == b' ' { 0 } else { byte };
                self.screen.draw_glyph(self.column, self.row, byte);
                self.column += 1;
            }
        }
    }

    fn new_line(&mut self) {
        self.column = 0;
        if self.row + 1 < self.rows {
            self.row += 1;
            return;
        }
        // Compare against the current screen before overwriting each row.
        for row in 0..self.rows {
            for column in 0..self.columns {
                let rows = self.rows;
                let text = self.text();
                let byte = if row + 1 == rows {
                    0
                } else {
                    text[row + 1][column]
                };
                if text[row][column] != byte {
                    text[row][column] = byte;
                    self.screen.draw_glyph(column, row, byte);
                }
            }
        }
    }

    fn backspace(&mut self) {
        if self.column == 0 {
            if self.row == 0 {
                return;
            }
            self.row -= 1;
            self.column = self.columns;
        }
        self.column -= 1;
        let (row, column) = (self.row, self.column);
        self.text()[row][column] = 0;
        self.screen.draw_glyph(column, row, b' ');
        self.screen.present();
    }

    fn clear(&mut self) {
        self.screen
            .fill_rect(0, 0, self.screen.width, self.screen.height, BACKGROUND);
        for row in self.text().iter_mut() {
            row.fill(0);
        }
        self.column = 0;
        self.row = 0;
        self.screen.present();
    }

    fn redraw(&mut self) {
        self.screen
            .fill_rect(0, 0, self.screen.width, self.screen.height, BACKGROUND);
        for row in 0..self.rows {
            for column in 0..self.columns {
                let byte = self.text()[row][column];
                self.screen
                    .draw_glyph(column, row, if byte == 0 { b' ' } else { byte });
            }
        }
        self.screen.present();
    }
}

impl Write for Console {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for character in text.chars() {
            // The font covers code page 437; show anything outside ASCII as '?'.
            let byte = if character.is_ascii() {
                character as u8
            } else {
                b'?'
            };
            self.put_byte(byte);
        }
        self.screen.present();
        Ok(())
    }
}
