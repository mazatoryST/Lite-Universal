//! What shows at the top of the picture: a warning, the limiter bar, the
//! shaders' progress, the textures being read and what a key did.

use crate::canvas::{Canvas, Picture, SLANT};
use crate::geometry::{Point, Rect, Size};
use crate::text::{self, Face, TextStyle};
use crate::theme::Theme;
use crate::{KeyHint, Limiter, count, widgets};

#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    /// Something hurts the frame rate, and what helps.
    Warning { headline: String, detail: String, keys: Vec<KeyHint> },
    /// What limits the frame rate, on one line.
    Limiter(Limiter),
    /// Work before or during play, with a bar while its length is known.
    Progress { headline: String, detail: Option<String>, done: Option<(u64, u64)>, warning: Option<String> },
    /// Something being read, on one line with how much of it, and its bar.
    Loading { headline: String, figure: String, fraction: f32 },
    /// What a key did, on one line.
    Said(String),
    /// Some of these (warnings aside) in one card, one under the other.
    Stack(Vec<Notice>),
}

impl Notice {
    /// The size with room for a panel at most `most` wide. A warning that
    /// does not fit on its usual width wraps.
    pub fn size(&self, most: f32) -> Size {
        self.layout(most).size
    }

    pub fn draw(&self, theme: &Theme, scale: f32, most: f32) -> Picture {
        self.draw_with_opacity(theme, scale, most, 100)
    }

    pub fn draw_with_opacity(&self, theme: &Theme, scale: f32, most: f32, opacity: u32) -> Picture {
        let layout = self.layout(most);
        let Size { width, height } = layout.size;
        let mut canvas = Canvas::panel(layout.size, scale, theme.bg, opacity);
        canvas.outline(Rect::new(0.0, 0.0, width, height), 10.0, 1.0, theme.line);
        if matches!(self, Self::Warning { .. }) {
            warning_icon(&mut canvas, theme, height);
        }
        for line in layout.lines {
            let colour = match line.tone {
                Tone::Normal => theme.fg,
                Tone::Muted => theme.muted,
                Tone::Warning => theme.warn,
            };
            canvas.text(line.at, &line.text, line.style, colour);
        }
        for (at, hint) in layout.hints {
            widgets::key_hint(&mut canvas, theme, at, hint);
        }
        for (rect, fraction) in layout.meters {
            widgets::meter(&mut canvas, theme, rect, fraction, true);
        }
        canvas.finish(10.0)
    }

    fn layout(&self, most: f32) -> Layout<'_> {
        let most = most.max(1.0);
        match self {
            Self::Warning { headline, detail, keys } => warning(headline, detail, keys, most),
            Self::Limiter(limit) => limiter(limit, most),
            Self::Progress { headline, detail, done, warning } => {
                progress(headline, detail.as_deref(), *done, warning.as_deref())
            }
            Self::Loading { headline, figure, fraction } => loading(headline, figure, *fraction),
            Self::Said(text) => said(text, most),
            Self::Stack(parts) => stack(parts, most),
        }
    }
}

#[derive(Clone, Copy)]
enum Tone {
    Normal,
    Muted,
    Warning,
}

struct Line {
    at: Point,
    text: String,
    style: TextStyle,
    tone: Tone,
}

#[derive(Default)]
struct Layout<'a> {
    size: Size,
    lines: Vec<Line>,
    hints: Vec<(Point, &'a KeyHint)>,
    meters: Vec<(Rect, f32)>,
}

impl Layout<'_> {
    fn line(&mut self, x: f32, middle: f32, text: String, style: TextStyle, tone: Tone) {
        let at = Point::new(x, text::baseline(middle, style));
        self.lines.push(Line { at, text, style, tone });
    }
}

const ICON_WIDTH: f32 = 56.0;
const BODY: TextStyle = TextStyle::new(Face::Regular, 14.5);

fn warning_icon(canvas: &mut Canvas, theme: &Theme, height: f32) {
    let middle = height / 2.0;
    // On taller, wrapped notices keep the tip clear of the headline.
    let lean = (middle * SLANT).min(10.0);
    canvas.polygon(&[
        Point::new(0.0, 0.0), Point::new(ICON_WIDTH + lean, 0.0),
        Point::new(ICON_WIDTH - lean, height), Point::new(0.0, height),
    ], theme.warn);

    let unit = 28.0 / 24.0;
    let point = |x: f32, y: f32| Point::new(ICON_WIDTH / 2.0 + (x - 12.0) * unit, middle + (y - 12.0) * unit);
    let top = point(12.0, 4.0);
    canvas.line(&[top, point(2.8, 20.0), point(21.2, 20.0), top], 2.6 * unit, theme.on_warn);
    canvas.line(&[point(12.0, 10.5), point(12.0, 14.5)], 2.6 * unit, theme.on_warn);
    canvas.circle(point(12.0, 17.25), 1.3 * unit, theme.on_warn);
}

fn warning<'a>(headline: &str, detail: &str, keys: &'a [KeyHint], most: f32) -> Layout<'a> {
    const TITLE: TextStyle = TextStyle::new(Face::Heading, 18.0);
    const LEFT: f32 = ICON_WIDTH + 15.0;
    const GAP: f32 = 15.0;
    let mut layout = Layout::default();
    let text_width = text::measure(headline, TITLE).max(text::measure(detail, BODY));
    let hints_width = keys.iter().map(|key| GAP + widgets::key_hint_width(key)).sum::<f32>();
    let extra = if keys.is_empty() { 0.0 } else { 12.0 + hints_width };
    let width = LEFT + text_width + extra + 18.0;
    let right = width.min(most) - 18.0;
    let available = (right - LEFT).max(0.0);
    let below = width > most;
    let lines = text::wrap(detail, BODY, available, 3);
    let mut height = 54.0 + 20.0 * lines.len() as f32;
    layout.line(LEFT, 27.0, text::fit(headline, TITLE, available), TITLE, Tone::Normal);
    for (i, line) in lines.into_iter().enumerate() {
        layout.line(LEFT, 49.0 + 20.0 * i as f32, line, BODY, Tone::Muted);
    }
    let (mut x, mut y) = (LEFT + text_width + GAP + 12.0, height / 2.0);
    if below && !keys.is_empty() {
        x = LEFT;
        height += 28.0;
        y = height - 25.0;
    }
    for key in keys {
        let w = widgets::key_hint_width(key);
        if below && x > LEFT && x + w > right {
            x = LEFT;
            y += 26.0;
            height += 26.0;
        }
        layout.hints.push((Point::new(x, y), key));
        x += w + GAP;
    }
    layout.size = Size::new(width.min(most), height);
    layout
}

fn limiter(limit: &Limiter, most: f32) -> Layout<'_> {
    let mut layout = Layout::default();
    let mut x = 16.0;
    let title = if limit.urgent { Tone::Warning } else { Tone::Normal };
    for (part, style, tone) in [
        (Some(limit.headline.as_str()), TextStyle::new(Face::Bold, 14.5), title),
        (limit.figure.as_deref(), BODY, Tone::Muted),
        (limit.tip.as_deref(), BODY, Tone::Muted),
    ] {
        let Some(part) = part.filter(|s| !s.is_empty()) else { continue };
        if !layout.lines.is_empty() {
            x += 11.0;
        }
        let fitted = text::fit(part, style, (most - 16.0 - x).max(0.0));
        let cut = fitted != part;
        let width = text::measure(&fitted, style);
        layout.line(x, 19.0, fitted, style, tone);
        x += width;
        if cut {
            break;
        }
    }
    layout.size = Size::new((x + 16.0).min(most), 38.0);
    layout
}

fn progress(headline: &str, detail: Option<&str>, done: Option<(u64, u64)>, warning: Option<&str>) -> Layout<'static> {
    const TITLE: TextStyle = TextStyle::new(Face::Heading, 17.0);
    const SMALL: TextStyle = TextStyle::new(Face::Regular, 14.0);
    const PAD: f32 = 18.0;
    const WIDTH: f32 = 400.0 - 2.0 * PAD;
    let mut layout = Layout::default();
    let mut title_width = WIDTH;
    let mut y = 38.0;
    fn paragraph(layout: &mut Layout<'_>, content: &str, tone: Tone, y: &mut f32) {
        for line in text::wrap(content, SMALL, WIDTH, 2) {
            layout.line(PAD, *y + 10.0, line, SMALL, tone);
            *y += 20.0;
        }
    }
    if let Some(detail) = detail {
        paragraph(&mut layout, detail, Tone::Muted, &mut y);
    }
    if let Some((ready, total)) = done.filter(|&(_, total)| total > 0) {
        let ready = ready.min(total);
        let percent = format!("{}%", u128::from(ready) * 100 / u128::from(total));
        let x = PAD + WIDTH - text::measure(&percent, TITLE);
        title_width = x - PAD - 10.0;
        layout.line(x, 25.0, percent, TITLE, Tone::Normal);
        let counts = format!("{} de {} pipelines listos", count(ready), count(total)).replace(',', ".");
        paragraph(&mut layout, &counts, Tone::Muted, &mut y);
        layout.meters.push((Rect::new(PAD, y + 10.0, WIDTH, 6.0), ready as f32 / total as f32));
        y += 16.0;
    }
    layout.line(PAD, 25.0, text::fit(headline, TITLE, title_width), TITLE, Tone::Normal);
    if let Some(warning) = warning {
        y += 6.0;
        paragraph(&mut layout, warning, Tone::Warning, &mut y);
    }
    layout.size = Size::new(400.0, y + 16.0);
    layout
}

/// As wide as [`progress`], with the same title and margins.
fn loading(headline: &str, figure: &str, fraction: f32) -> Layout<'static> {
    const TITLE: TextStyle = TextStyle::new(Face::Heading, 17.0);
    const PAD: f32 = 18.0;
    const WIDTH: f32 = 400.0 - 2.0 * PAD;
    let mut layout = Layout::default();
    let figure = text::fit(figure, TITLE, WIDTH * 0.6);
    let x = PAD + WIDTH - text::measure(&figure, TITLE);
    layout.line(PAD, 25.0, text::fit(headline, TITLE, (x - PAD - 10.0).max(0.0)), TITLE, Tone::Normal);
    layout.line(x, 25.0, figure, TITLE, Tone::Normal);
    layout.meters.push((Rect::new(PAD, 44.0, WIDTH, 6.0), fraction));
    layout.size = Size::new(400.0, 66.0);
    layout
}

fn said(text: &str, most: f32) -> Layout<'static> {
    const STYLE: TextStyle = TextStyle::new(Face::Bold, 14.5);
    const PAD: f32 = 18.0;
    let mut layout = Layout::default();
    let text = text::fit(text, STYLE, (most - 2.0 * PAD).max(0.0));
    let width = text::measure(&text, STYLE) + 2.0 * PAD;
    layout.line(PAD, 21.0, text, STYLE, Tone::Normal);
    layout.size = Size::new(width.min(most), 42.0);
    layout
}

/// One card of all the parts, as wide as the widest.
fn stack(parts: &[Notice], most: f32) -> Layout<'_> {
    // What is free under one part and over the next is not wanted twice.
    const LAP: f32 = 14.0;
    let mut layout = Layout::default();
    for part in parts {
        let part = part.layout(most);
        let down = (layout.size.height - LAP).max(0.0);
        let under = |at: Point| Point::new(at.x, at.y + down);
        layout.lines.extend(part.lines.into_iter().map(|line| Line { at: under(line.at), ..line }));
        layout.hints.extend(part.hints.into_iter().map(|(at, hint)| (under(at), hint)));
        layout.meters.extend(part.meters.into_iter().map(|(bar, f)| (Rect { y: bar.y + down, ..bar }, f)));
        layout.size = Size::new(layout.size.width.max(part.size.width), down + part.size.height);
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_picture(notice: &Notice, most: f32) {
        let size = notice.size(most);
        for scale in [0.82, 1.0, 1.375] {
            let picture = notice.draw(&Theme::EMBER, scale, most);
            assert_eq!(picture.width, (size.width * scale).round().max(1.0) as u32);
            assert_eq!(picture.height, (size.height * scale).round().max(1.0) as u32);
        }
    }

    #[test]
    fn warning_moves_hints_below_wrapped_text() {
        let notice = Notice::Warning {
            headline: "VRAM nearly full".into(),
            detail: "FPS drops, stutters and blurry textures are likely. Lower the texture quality.".into(),
            keys: vec![
                KeyHint { keys: vec!["F10".into()], action: "Settings".into() },
                KeyHint { keys: vec!["F11".into()], action: "Dismiss".into() },
            ],
        };
        let wide = notice.layout(1280.0);
        assert_eq!(wide.lines.len(), 2);
        assert!(wide.hints[0].0.x > wide.lines[1].at.x + text::measure(&wide.lines[1].text, BODY));
        for most in [320.0, 200.0] {
            let narrow = notice.layout(most);
            assert!(narrow.size.width <= most && narrow.size.height > wide.size.height);
            assert!((3..=4).contains(&narrow.lines.len()));
            assert_eq!(narrow.hints.len(), 2);
            for (at, hint) in narrow.hints {
                assert!(at.y > narrow.lines.last().unwrap().at.y);
                assert!(at.x + widgets::key_hint_width(hint) <= most);
            }
            check_picture(&notice, most);
        }
        check_picture(&notice, 1280.0);
    }

    #[test]
    fn limiter_keeps_the_figure_and_cuts_the_tip_on_one_line() {
        let notice = Notice::Limiter(Limiter {
            headline: "GPU is the limit".into(),
            figure: Some("97% busy".into()),
            tip: Some("Turn on frame generation or lower the upscaling mode".into()),
            urgent: false,
        });
        let narrow = notice.layout(300.0);
        assert_eq!(narrow.size.height, notice.size(1280.0).height);
        assert_eq!(narrow.lines[1].text, "97% busy");
        assert!(narrow.lines[2].text.ends_with('…'));
        assert!(narrow.size.width <= 300.0);
        check_picture(&notice, 300.0);
    }

    #[test]
    fn progress_handles_unknown_and_large_totals() {
        let notice = |done| Notice::Progress {
            headline: "Preparing shaders".into(),
            detail: Some("Compiling missing shaders".into()),
            done,
            warning: Some("Low available RAM".into()),
        };
        for done in [None, Some((0, 0)), Some((10, 0))] {
            let view = notice(done);
            let layout = view.layout(320.0);
            assert!(layout.meters.is_empty());
            assert!(!layout.lines.iter().any(|line| line.text.ends_with('%')));
            check_picture(&view, 320.0);
        }
        let normal = notice(Some((5_607, 18_204)));
        let layout = normal.layout(1280.0);
        assert!(layout.lines.iter().any(|line| line.text == "5.607 de 18.204 pipelines listos"));
        assert!(layout.lines.iter().any(|line| line.text == "30%"));
        assert_eq!(count(u64::MAX), "18,446,744,073,709,551,615");
        for (ready, total) in [(u64::MAX - 1, u64::MAX), (u64::MAX, 1)] {
            let view = notice(Some((ready, total)));
            let layout = view.layout(1280.0);
            assert!((0.0..=1.0).contains(&layout.meters[0].1));
            assert!(layout.lines.iter().all(|line| line.at.x + text::measure(&line.text, line.style) <= 400.0));
            check_picture(&view, 1280.0);
        }
    }

    fn texts(layout: &Layout<'_>) -> Vec<String> {
        layout.lines.iter().map(|line| line.text.clone()).collect()
    }

    fn textures() -> Notice {
        Notice::Loading { headline: "Cargando texturas".into(), figure: "1,0 de 4,0 GB".into(), fraction: 0.25 }
    }

    #[test]
    fn loading_says_how_much_beside_its_name_over_its_bar() {
        let view = textures();
        let layout = view.layout(1280.0);
        assert_eq!(texts(&layout), ["Cargando texturas", "1,0 de 4,0 GB"]);
        assert_eq!(layout.lines[0].at.y, layout.lines[1].at.y);
        assert!(layout.lines[1].at.x > layout.lines[0].at.x + text::measure("Cargando texturas", layout.lines[0].style));
        let [(bar, fraction)] = layout.meters.as_slice() else { panic!("one bar") };
        assert_eq!(*fraction, 0.25);
        assert!(bar.y > layout.lines[0].at.y && bar.bottom() < layout.size.height);
        check_picture(&view, 1280.0);
        // Long texts are cut and never meet.
        let long = Notice::Loading { headline: "texturas ".repeat(20), figure: "9".repeat(80), fraction: f32::NAN };
        let layout = long.layout(1280.0);
        let [name, figure] = layout.lines.as_slice() else { panic!("two texts") };
        assert!(name.at.x + text::measure(&name.text, name.style) <= figure.at.x);
        assert!(figure.at.x + text::measure(&figure.text, figure.style) <= 400.0);
        check_picture(&long, 1280.0);
    }

    #[test]
    fn what_a_key_did_is_one_line_as_wide_as_it_needs() {
        let view = Notice::Said("Generación de cuadros: 2x (F1)".into());
        let layout = view.layout(1280.0);
        assert_eq!(texts(&layout), ["Generación de cuadros: 2x (F1)"]);
        assert!(layout.meters.is_empty() && layout.size.width < 400.0);
        check_picture(&view, 1280.0);
        let narrow = view.layout(120.0);
        assert!(narrow.size.width <= 120.0 && narrow.lines[0].text.ends_with('…'));
    }

    #[test]
    fn a_stack_puts_each_part_under_the_one_before_in_one_card() {
        let pipelines = Notice::Progress {
            headline: "Compilando pipelines".into(), detail: None, done: Some((17, 42)), warning: None,
        };
        let said = Notice::Said("Modo fluido: apagado (F2)".into());
        let alone = [&pipelines, &textures(), &said].map(|part| part.size(1280.0).height);
        let view = Notice::Stack(vec![pipelines, textures(), said]);
        let layout = view.layout(1280.0);
        assert_eq!(layout.size.width, 400.0);
        assert!(layout.size.height < alone.iter().sum::<f32>() && layout.size.height > alone[0] + alone[1] / 2.0);
        let [first, second] = layout.meters.as_slice() else { panic!("two bars") };
        let at = |text: &str| layout.lines.iter().find(|line| line.text == text).unwrap().at.y;
        assert!(at("Compilando pipelines") < first.0.y);
        assert!(first.0.bottom() < at("Cargando texturas") - 10.0);
        assert!(at("Cargando texturas") < second.0.y);
        assert!(second.0.bottom() < at("Modo fluido: apagado (F2)") - 10.0);
        assert!(layout.lines.iter().all(|line| line.at.y < layout.size.height));
        check_picture(&view, 1280.0);
        assert_eq!(Notice::Stack(Vec::new()).size(1280.0), Size::default());
    }
}
