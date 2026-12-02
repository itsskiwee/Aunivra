//! One small movable window over the text console.

use crate::{graphics, mouse::PointerEvent};

const WIDTH: usize = 340;
const HEIGHT: usize = 220;
const TITLE_HEIGHT: usize = 28;
const LEFT_BUTTON: u8 = 1;

const WINDOW: graphics::Color = graphics::Color(22, 29, 39);
const TITLE: graphics::Color = graphics::Color(43, 69, 97);
const EDGE: graphics::Color = graphics::Color(112, 138, 164);
const BUTTON: graphics::Color = graphics::Color(40, 55, 72);
const CURSOR: graphics::Color = graphics::Color(245, 245, 245);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    None,
    Help,
    Clear,
}

struct Gui {
    x: usize,
    y: usize,
    screen_width: usize,
    screen_height: usize,
    pointer_x: usize,
    pointer_y: usize,
    buttons: u8,
    dragging: bool,
    visible: bool,
}

static mut GUI: Option<Gui> = None;

pub fn initialize() {
    let (screen_width, screen_height) = graphics::dimensions();
    if screen_width < WIDTH || screen_height < HEIGHT {
        return;
    }
    let gui = Gui {
        x: screen_width - WIDTH - 16,
        y: screen_height - HEIGHT - 24,
        screen_width,
        screen_height,
        pointer_x: screen_width / 2,
        pointer_y: screen_height / 2,
        buttons: 0,
        dragging: false,
        visible: true,
    };
    // SAFETY: the one foreground kernel loop owns GUI state.
    unsafe { GUI = Some(gui) };
    render();
    crate::serial_line("AUNIVRA: GUI_READY");
}

pub fn handle(event: PointerEvent) -> Action {
    // SAFETY: called only by the foreground loop, never from the IRQ handler.
    let Some(gui) = (unsafe { (*core::ptr::addr_of_mut!(GUI)).as_mut() }) else {
        return Action::None;
    };
    let old_buttons = gui.buttons;
    gui.buttons = event.buttons;
    gui.pointer_x = (gui.pointer_x as i32 + i32::from(event.dx))
        .clamp(0, gui.screen_width.saturating_sub(1) as i32) as usize;
    gui.pointer_y = (gui.pointer_y as i32 - i32::from(event.dy))
        .clamp(0, gui.screen_height.saturating_sub(1) as i32) as usize;

    if gui.dragging && gui.buttons & LEFT_BUTTON != 0 {
        gui.x = (gui.x as i32 + i32::from(event.dx))
            .clamp(0, gui.screen_width.saturating_sub(WIDTH) as i32) as usize;
        gui.y = (gui.y as i32 - i32::from(event.dy))
            .clamp(0, gui.screen_height.saturating_sub(HEIGHT) as i32) as usize;
    }

    let pressed = gui.buttons & LEFT_BUTTON != 0 && old_buttons & LEFT_BUTTON == 0;
    let mut action = Action::None;
    if gui.buttons & LEFT_BUTTON == 0 {
        gui.dragging = false;
    } else if pressed {
        if !gui.visible && gui.pointer_x < 40 && gui.pointer_y < 40 {
            gui.visible = true;
        } else if gui.visible {
            if inside(gui, WIDTH - 34, 2, 30, TITLE_HEIGHT - 2) {
                gui.visible = false;
            } else if inside(gui, 12, HEIGHT - 42, 88, 30) {
                action = Action::Help;
            } else if inside(gui, 110, HEIGHT - 42, 88, 30) {
                action = Action::Clear;
            } else if inside(gui, 0, 0, WIDTH, TITLE_HEIGHT) {
                gui.dragging = true;
            }
        }
    }
    render_gui(gui);
    action
}

pub fn redraw() {
    render();
}

fn inside(gui: &Gui, x: usize, y: usize, width: usize, height: usize) -> bool {
    gui.pointer_x >= gui.x + x
        && gui.pointer_x < gui.x + x + width
        && gui.pointer_y >= gui.y + y
        && gui.pointer_y < gui.y + y + height
}

fn render() {
    // SAFETY: only the foreground context mutates the UI state.
    if let Some(gui) = unsafe { (*core::ptr::addr_of_mut!(GUI)).as_mut() } {
        render_gui(gui);
    }
}

fn render_gui(gui: &Gui) {
    graphics::redraw_console();
    if gui.visible {
        graphics::fill_rect(gui.x, gui.y, WIDTH, HEIGHT, WINDOW);
        graphics::fill_rect(gui.x, gui.y, WIDTH, 2, EDGE);
        graphics::fill_rect(gui.x, gui.y + HEIGHT - 2, WIDTH, 2, EDGE);
        graphics::fill_rect(gui.x, gui.y, 2, HEIGHT, EDGE);
        graphics::fill_rect(gui.x + WIDTH - 2, gui.y, 2, HEIGHT, EDGE);
        graphics::fill_rect(gui.x + 2, gui.y + 2, WIDTH - 4, TITLE_HEIGHT, TITLE);
        graphics::draw_text_at(gui.x + 12, gui.y + 8, "AUNIVRA / SHELL");
        graphics::draw_text_at(gui.x + WIDTH - 24, gui.y + 8, "X");
        graphics::draw_text_at(gui.x + 18, gui.y + 56, "Keyboard shell ready.");
        graphics::draw_text_at(gui.x + 18, gui.y + 82, "Type help at the prompt.");
        graphics::draw_text_at(gui.x + 18, gui.y + 108, "Mouse: drag this window.");
        graphics::fill_rect(gui.x + 12, gui.y + HEIGHT - 42, 88, 30, BUTTON);
        graphics::fill_rect(gui.x + 110, gui.y + HEIGHT - 42, 88, 30, BUTTON);
        graphics::draw_text_at(gui.x + 34, gui.y + HEIGHT - 34, "HELP");
        graphics::draw_text_at(gui.x + 132, gui.y + HEIGHT - 34, "CLEAR");
        graphics::fill_rect(gui.pointer_x, gui.pointer_y, 7, 7, CURSOR);
    } else {
        graphics::fill_rect(8, 8, 28, 28, TITLE);
        graphics::draw_text_at(18, 14, "A");
        graphics::fill_rect(gui.pointer_x, gui.pointer_y, 7, 7, CURSOR);
    }
}
