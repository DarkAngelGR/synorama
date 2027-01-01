//! Draws the Media page of the island.
use crate::draw::*;
use crate::island::{Hit, LEFT, OPEN_W};
use crate::library::{Download, Library, Step, View, EPISODES, SHOWS, VIEWS};
use crate::pages::{empty, row, scrollbar, Look, SOFT};

const ACROSS: usize = 5;
const ROWS: usize = 5;
const ORANGE: u32 = 0xff9f0a;
const SEARCH: Rect = Rect::new(LEFT + 16.0, 42.0, OPEN_W - 32.0, 26.0);

fn tab(i: usize) -> Rect {
    Rect::new(LEFT + 50.0 + i as f32 * 100.0, 12.0, 96.0, 24.0)
}

fn poster(slot: usize) -> Rect {
    Rect::new(LEFT + 22.0 + slot as f32 * 74.0, 74.0, 60.0, 90.0)
}

fn action() -> Rect {
    Rect::new(LEFT + OPEN_W - 108.0, 168.0, 92.0, 24.0)
}

fn connect() -> Rect {
    Rect::new(LEFT + OPEN_W / 2.0 - 70.0, 146.0, 140.0, 28.0)
}

pub fn furthest(l: &Library) -> usize {
    match l.view {
        View::Activity => l.downloads.iter().map(Vec::len).sum::<usize>().saturating_sub(ROWS),
        View::Requests => l.found.len().saturating_sub(ACROSS),
        View::Coming => l.coming.iter().map(Vec::len).sum::<usize>().saturating_sub(ROWS),
    }
}

pub fn buttons(l: &Library, scroll: usize) -> Vec<(Hit, Rect)> {
    if !l.used() {
        return vec![(Hit::Connect, connect())];
    }
    let mut v: Vec<(Hit, Rect)> = VIEWS.iter().enumerate().map(|(i, (view, _))| (Hit::LibraryView(*view), tab(i))).collect();
    if l.view == View::Requests {
        v.push((Hit::Search, SEARCH));
        v.extend((scroll..l.found.len()).take(ACROSS).enumerate().map(|(slot, i)| (Hit::Found(i), poster(slot))));
        if l.found.get(l.picked).is_some_and(|f| matches!(f.step, Step::Ready | Step::Failed(_))) {
            v.push((Hit::Request, action()));
        }
    }
    v
}

pub fn draw(p: &Painter, l: &Library, look: &Look) {
    let (white, soft, accent) = (rgba(0xffffff, 1.0), rgba(SOFT.0, SOFT.1), rgba(look.accent, 1.0));
    if !l.used() {
        p.text("\u{E8B2}", Rect::new(LEFT, 44.0, OPEN_W, 40.0), 28.0, false, soft, Align::Center, ICONS, false);
        p.text("See downloads and request movies and shows", Rect::new(LEFT + 20.0, 90.0, OPEN_W - 40.0, 22.0), 12.5, false, white, Align::Center, TEXT, false);
        p.text("Works with your own Radarr and Sonarr", Rect::new(LEFT + 20.0, 110.0, OPEN_W - 40.0, 20.0), 11.5, false, soft, Align::Center, TEXT, false);
        let r = connect();
        p.round(r, r.h / 2.0, accent);
        p.text("Connect...", r, 11.5, true, rgba(0x000000, 1.0), Align::Center, TEXT, false);
        return;
    }
    for (i, (view, name)) in VIEWS.iter().enumerate() {
        let (r, on) = (tab(i), l.view == *view);
        if on || look.hover == Some(Hit::LibraryView(*view)) {
            p.round(r, r.h / 2.0, rgba(0xffffff, if on { 0.2 } else { 0.1 }));
        }
        p.text(name, r, 12.0, on, if on { white } else { soft }, Align::Center, TEXT, false);
    }
    match l.view {
        View::Activity => {
            let all = l.activity();
            match l.problem() {
                Some(why) if all.is_empty() => return empty(p, "\u{E783}", &why),
                _ if all.is_empty() && !l.known() => return empty(p, "\u{E896}", "Looking..."),
                _ if all.is_empty() => return empty(p, "\u{E896}", "Nothing is downloading"),
                _ => {}
            }
            for (slot, d) in all.iter().skip(look.scroll).take(ROWS).enumerate() {
                download(p, d, row(slot), accent);
            }
        }
        View::Coming => {
            let all = l.upcoming();
            match l.problem() {
                Some(why) if all.is_empty() => return empty(p, "\u{E783}", &why),
                _ if all.is_empty() && !l.known() => return empty(p, "\u{E787}", "Looking..."),
                _ if all.is_empty() => return empty(p, "\u{E787}", "Nothing in the next month"),
                _ => {}
            }
            for (slot, c) in all.iter().skip(look.scroll).take(ROWS).enumerate() {
                let r = row(slot);
                p.round(r, 8.0, rgba(0xffffff, 0.06));
                p.text(&c.when, Rect::new(r.x + 10.0, r.y, 96.0, r.h), 11.5, false, soft, Align::Left, TEXT, false);
                p.text(&c.title, Rect::new(r.x + 110.0, r.y, r.w - 190.0, r.h), 12.0, true, white, Align::Left, TEXT, false);
                p.text(&c.detail, Rect::new(r.x + r.w - 80.0, r.y, 70.0, r.h), 11.5, false, soft, Align::Right, TEXT, false);
            }
        }
        View::Requests => return requests(p, l, look),
    }
    scrollbar(p, look, furthest(l));
}

fn download(p: &Painter, d: &Download, r: Rect, accent: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F) {
    let (white, soft) = (rgba(0xffffff, 1.0), rgba(SOFT.0, SOFT.1));
    p.round(r, 8.0, rgba(0xffffff, 0.06));
    let color = if d.stuck { rgba(ORANGE, 1.0) } else { accent };
    let state = if d.stuck { d.state.clone() } else if d.state.is_empty() { format!("{:.0}%", d.done * 100.0) } else { format!("{:.0}%  ·  {}", d.done * 100.0, d.state) };
    let room = (p.measure(&state, 11.0, false) + 4.0).min(r.w * 0.5);
    let left = r.w - room - 26.0;
    let title = (p.measure(&d.title, 12.0, true) + 2.0).min(left);
    p.text(&d.title, Rect::new(r.x + 10.0, r.y, title, r.h - 5.0), 12.0, true, white, Align::Left, TEXT, false);
    if left - title > 34.0 {
        p.text(&d.detail, Rect::new(r.x + 16.0 + title, r.y, left - title - 6.0, r.h - 5.0), 11.0, false, soft, Align::Left, TEXT, false);
    }
    p.text(&state, Rect::new(r.x + r.w - 10.0 - room, r.y, room, r.h - 5.0), 11.0, false, if d.stuck { color } else { soft }, Align::Right, TEXT, false);
    p.bar(Rect::new(r.x + 10.0, r.y + r.h - 6.0, r.w - 20.0, 2.5), d.done, color);
}

fn requests(p: &Painter, l: &Library, look: &Look) {
    let (white, soft, accent) = (rgba(0xffffff, 1.0), rgba(SOFT.0, SOFT.1), rgba(look.accent, 1.0));
    let typing = look.picked.is_some();
    p.round(SEARCH, 13.0, rgba(0xffffff, if typing || look.hover == Some(Hit::Search) { 0.16 } else { 0.1 }));
    p.text("\u{E721}", Rect::new(SEARCH.x + 6.0, SEARCH.y, 24.0, SEARCH.h), 11.5, false, soft, Align::Center, ICONS, false);
    let field = Rect::new(SEARCH.x + 32.0, SEARCH.y, SEARCH.w - 46.0, SEARCH.h);
    if l.text.is_empty() {
        p.text(if typing { "Type a name, then press Enter" } else { "Click to search for a movie or show" }, Rect::new(field.x + 4.0, field.y, field.w - 4.0, field.h), 12.5, false, soft, Align::Left, TEXT, false);
    }
    // The end of a long text stays in view while typing. Spaces at the end are not measured, hence the dot.
    let wide = if l.text.is_empty() { 0.0 } else { p.measure(&format!("{}.", l.text), 12.5, false) - p.measure(".", 12.5, false) };
    let shift = (wide - field.w + 3.0).max(0.0);
    p.clip(field);
    p.text(&l.text, Rect::new(field.x - shift, field.y, wide + 20.0, field.h), 12.5, false, white, Align::Left, TEXT, false);
    p.unclip();
    if typing {
        p.round(Rect::new(field.x - shift + wide + 1.0, field.y + 6.0, 1.5, field.h - 12.0), 0.0, accent);
    }
    let note = |text: &str| p.text(text, Rect::new(LEFT + 20.0, 104.0, OPEN_W - 40.0, 24.0), 12.5, false, soft, Align::Center, TEXT, false);
    if l.searching {
        return note("Searching...");
    }
    if l.found.is_empty() {
        return note(if !l.trouble.is_empty() { &l.trouble } else if l.settled() { "Nothing found" } else { "" });
    }
    for (slot, (i, f)) in l.found.iter().enumerate().skip(look.scroll).take(ACROSS).enumerate() {
        let (r, on) = (poster(slot), i == l.picked);
        if f.poster.is_some() {
            p.art(f.poster.as_ref(), r, 8.0);
        } else {
            p.round(r, 8.0, rgba(0xffffff, 0.1));
            p.text(&f.title, Rect::new(r.x + 5.0, r.y + 8.0, r.w - 10.0, r.h - 16.0), 10.0, true, soft, Align::Center, TEXT, true);
        }
        if matches!(f.step, Step::Owned | Step::Done) {
            p.circle(r.x + r.w - 10.0, r.y + 10.0, 8.0, rgba(0x000000, 0.75));
            p.text("\u{E73E}", Rect::new(r.x + r.w - 18.0, r.y + 2.0, 16.0, 16.0), 9.0, false, accent, Align::Center, ICONS, false);
        }
        if on || look.hover == Some(Hit::Found(i)) {
            let edge = if on { accent } else { rgba(0xffffff, 0.5) };
            p.outline(Rect::new(r.x - 1.5, r.y - 1.5, r.w + 3.0, r.h + 3.0), 9.0, edge);
            if on {
                p.outline(Rect::new(r.x - 2.5, r.y - 2.5, r.w + 5.0, r.h + 5.0), 10.0, edge);
            }
        }
    }
    // A thin marker shows there are more to the side.
    let more = furthest(l);
    if more > 0 {
        let track = OPEN_W - 44.0;
        let w = track * ACROSS as f32 / l.found.len() as f32;
        p.round(Rect::new(LEFT + 22.0 + (track - w) * look.scroll as f32 / more as f32, 193.0, w, 2.0), 1.0, rgba(0xffffff, 0.25));
    }
    let Some(f) = l.found.get(l.picked) else { return };
    let line = action();
    let words = Rect::new(LEFT + 20.0, line.y, line.x - LEFT - 28.0, line.h);
    if let Step::Failed(why) = &f.step {
        p.text(why, words, 11.5, false, rgba(ORANGE, 1.0), Align::Left, TEXT, false);
    } else {
        let year = if f.year > 0 { format!("  {}", f.year) } else { String::new() };
        let title = format!("{}{year}", f.title);
        let mut about = vec![if f.which == SHOWS { "Show" } else { "Movie" }.to_string()];
        if f.step == Step::Ready {
            if f.which == SHOWS {
                about.push(EPISODES[l.episodes].1.into());
            }
            about.extend(Some(l.quality_name(f.which)).filter(|q| !q.is_empty()));
        }
        let about = about.join("  ·  ");
        // The details matter more than the end of a long title.
        let room = (p.measure(&about, 11.0, false) + 6.0).min(words.w * 0.62);
        let wide = (p.measure(&title, 12.0, true) + 2.0).min(words.w - room - 8.0);
        p.text(&title, Rect { w: wide, ..words }, 12.0, true, white, Align::Left, TEXT, false);
        p.text(&about, Rect::new(words.x + wide + 8.0, words.y, room, words.h), 11.0, false, soft, Align::Left, TEXT, false);
    }
    let (text, can) = match &f.step {
        Step::Ready => ("Request", true),
        Step::Failed(_) => ("Try again", true),
        Step::Owned => ("In library", false),
        Step::Sending => ("Asking...", false),
        Step::Done => ("Requested", false),
    };
    if can {
        p.round(line, line.h / 2.0, accent);
    }
    p.text(text, line, 11.5, true, if can { rgba(0x000000, 1.0) } else { soft }, Align::Center, TEXT, false);
}
