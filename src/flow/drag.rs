//! Draggable photo, certificate icons, and blog figures. Mouse drags start
//! immediately; touch drags need a 450 ms hold so ordinary swipes scroll.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, Event, HtmlElement, Node};

use super::controller::{document, page_scroll, queue_drag_move, schedule_all, set_style, take_drag_move, window, SCROLL_LOCK};

const HOLD_MS: i32 = 450;
const HOLD_SLOP: f64 = 8.0;
const DRAG_THRESHOLD: f64 = 4.0;
const CLICK_SUPPRESS_MS: f64 = 400.0;

type Cb = Closure<dyn FnMut(Event)>;

fn now() -> f64 {
    window().performance().map_or(0.0, |p| p.now())
}

fn num(v: &JsValue, key: &str) -> f64 {
    js_sys::Reflect::get(v, &key.into()).ok().and_then(|v| v.as_f64()).unwrap_or(0.0)
}

fn client_xy(v: &JsValue) -> (f64, f64) {
    (num(v, "clientX"), num(v, "clientY"))
}

fn touches(list: &web_sys::TouchList) -> impl Iterator<Item = web_sys::Touch> + '_ {
    (0..list.length()).filter_map(|i| list.item(i))
}

/// Pins the body for a held touch drag (cancelling `touchmove` alone does not
/// reliably stop mobile scrolling). Returns the restore function.
fn lock_touch_scroll() -> Box<dyn FnOnce()> {
    let doc = document();
    let (body, root): (HtmlElement, HtmlElement) = (doc.body().unwrap(), doc.document_element().unwrap().unchecked_into());
    let w = window();
    let pos = (w.scroll_x().unwrap_or(0.0), w.scroll_y().unwrap_or(0.0));
    let width = body.get_bounding_client_rect().width();
    // (element, property, old value, old priority, restore one frame later)
    type Saved = (HtmlElement, &'static str, String, String, bool);
    let mut saved: Vec<Saved> = Vec::new();
    let mut set = |el: &HtmlElement, prop: &'static str, value: String, later: bool| {
        let s = el.style();
        saved.push((el.clone(), prop, s.get_property_value(prop).unwrap_or_default(), s.get_property_priority(prop), later));
        let _ = s.set_property(prop, &value);
    };
    SCROLL_LOCK.set(Some(pos));
    for (prop, value) in [("scroll-behavior", "auto"), ("overflow-anchor", "none"), ("overflow", "hidden"), ("touch-action", "none")] {
        set(&root, prop, value.into(), matches!(prop, "scroll-behavior" | "overflow-anchor"));
    }
    set(&body, "position", "fixed".into(), false);
    set(&body, "top", format!("{}px", -pos.1), false);
    set(&body, "left", format!("{}px", -pos.0), false);
    set(&body, "width", format!("{width}px"), false);
    Box::new(move || {
        fn restore((el, prop, value, priority, _): &Saved) {
            let s = el.style();
            if value.is_empty() {
                let _ = s.remove_property(prop);
            } else {
                let _ = s.set_property_with_priority(prop, value, priority);
            }
        }
        // Restore with anchoring and smooth scrolling still disabled, so neither
        // can move the restored viewport position.
        saved.iter().rev().filter(|e| !e.4).for_each(restore);
        SCROLL_LOCK.set(None);
        window().scroll_to_with_x_and_y(pos.0, pos.1);
        let later = Closure::once_into_js(move || saved.iter().filter(|e| e.4).for_each(restore));
        let _ = window().request_animation_frame(later.unchecked_ref());
    })
}

#[derive(Default)]
struct Floating {
    dock_on_drop: bool,
    moved: Cell<bool>,
    popped: Cell<bool>,
    last_drag_end: Cell<f64>,
    placeholder: RefCell<Option<Node>>,
    card: RefCell<Option<Element>>,
}

struct Window {
    pointer_move: Cb,
    pointer_end: Cb,
    extra_touch: Cb,
    touch_move: Cb,
    touch_end: Cb,
    cancel: Cb,
}

struct Drag {
    el: HtmlElement,
    floating: Option<Floating>,
    win: Window,
    hold: Closure<dyn FnMut()>,
    // Gesture state (`bindImageDrag`).
    pointer_id: Cell<Option<i32>>,
    touch_id: Cell<Option<i32>>,
    hold_timer: Cell<i32>,
    touch_active: Cell<bool>,
    touch_start: Cell<(f64, f64)>,
    suppress_click_until: Cell<f64>,
    unlock: RefCell<Option<Box<dyn FnOnce()>>>,
    // Drag state.
    dragging: Cell<bool>,
    start: Cell<(f64, f64)>,
    base: Cell<(f64, f64)>,
    offset: Cell<(f64, f64)>,
}

thread_local! {
    /// Every draggable, reset to its default on client-side navigation.
    static DRAGGABLES: RefCell<Vec<Rc<Drag>>> = const { RefCell::new(Vec::new()) };
}

fn cb(weak: &Weak<Drag>, f: fn(&Drag, Event)) -> Cb {
    let weak = weak.clone();
    Closure::new(move |e: Event| {
        if let Some(d) = weak.upgrade() {
            f(&d, e)
        }
    })
}

fn add(target: &web_sys::EventTarget, event: &str, cb: &Cb, passive: Option<bool>, capture: bool) {
    let o = web_sys::AddEventListenerOptions::new();
    if let Some(p) = passive {
        o.set_passive(p);
    }
    o.set_capture(capture);
    let _ = target.add_event_listener_with_callback_and_add_event_listener_options(event, cb.as_ref().unchecked_ref(), &o);
}

impl Drag {
    fn new(el: HtmlElement, floating: Option<Floating>) -> Rc<Self> {
        let d = Rc::new_cyclic(|w: &Weak<Drag>| {
            let hold_weak = w.clone();
            Drag {
                win: Window {
                    pointer_move: cb(w, |d, e| {
                        if Some(num(&e, "pointerId") as i32) == d.pointer_id.get() {
                            let xy = client_xy(&e);
                            d.drag_move(xy, &e);
                        }
                    }),
                    pointer_end: cb(w, |d, e| {
                        if Some(num(&e, "pointerId") as i32) == d.pointer_id.get() {
                            d.cancel();
                        }
                    }),
                    extra_touch: cb(w, |d, e| {
                        if e.unchecked_ref::<web_sys::TouchEvent>().touches().length() != 1 {
                            d.cancel();
                        }
                    }),
                    touch_move: cb(w, Drag::touch_move),
                    touch_end: cb(w, |d, e| {
                        let te: &web_sys::TouchEvent = e.unchecked_ref();
                        if !touches(&te.changed_touches()).any(|t| Some(t.identifier()) == d.touch_id.get()) {
                            return;
                        }
                        if d.touch_active.get() && e.cancelable() {
                            e.prevent_default();
                        }
                        d.cancel();
                    }),
                    cancel: cb(w, |d, _| d.cancel()),
                },
                hold: Closure::new(move || {
                    let Some(d) = hold_weak.upgrade() else { return };
                    if !d.el.is_connected() {
                        return d.cancel();
                    }
                    d.touch_active.set(true);
                    *d.unlock.borrow_mut() = Some(lock_touch_scroll());
                    let _ = d.el.class_list().add_1("touch-drag-ready");
                    d.drag_start(d.touch_start.get(), None);
                }),
                el,
                floating,
                pointer_id: Cell::new(None),
                touch_id: Cell::new(None),
                hold_timer: Cell::new(0),
                touch_active: Cell::new(false),
                touch_start: Cell::new((0.0, 0.0)),
                suppress_click_until: Cell::new(0.0),
                unlock: RefCell::new(None),
                dragging: Cell::new(false),
                start: Cell::new((0.0, 0.0)),
                base: Cell::new((0.0, 0.0)),
                offset: Cell::new((0.0, 0.0)),
            }
        });
        d.bind();
        d
    }

    /// Element listeners (`bindImageDrag`), kept for the element's lifetime.
    fn bind(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        let el = &self.el;
        set_style(el, "touch-action", "auto");
        set_style(el, "cursor", "grab");
        let pointer_down = cb(&w, |d, e| {
            let pe: &web_sys::PointerEvent = e.unchecked_ref();
            if pe.pointer_type() == "touch" || pe.button() != 0 || !pe.is_primary() || d.pointer_id.get().is_some() || d.touch_id.get().is_some() {
                return;
            }
            d.pointer_id.set(Some(pe.pointer_id()));
            let win = window();
            add(&win, "pointermove", &d.win.pointer_move, None, false);
            add(&win, "pointerup", &d.win.pointer_end, None, false);
            add(&win, "pointercancel", &d.win.pointer_end, None, false);
            add(&win, "blur", &d.win.cancel, None, false);
            d.drag_start(client_xy(&e), Some(&e));
        });
        let touch_start = cb(&w, |d, e| {
            let te: &web_sys::TouchEvent = e.unchecked_ref();
            if te.touches().length() != 1 || d.touch_id.get().is_some() || d.pointer_id.get().is_some() {
                return;
            }
            let Some(t) = te.changed_touches().item(0) else { return };
            d.touch_id.set(Some(t.identifier()));
            d.touch_start.set((t.client_x() as f64, t.client_y() as f64));
            let win = window();
            add(&win, "touchstart", &d.win.extra_touch, Some(true), false);
            add(&win, "touchmove", &d.win.touch_move, Some(false), false);
            add(&win, "touchend", &d.win.touch_end, Some(false), false);
            add(&win, "touchcancel", &d.win.touch_end, Some(true), false);
            add(&win, "blur", &d.win.cancel, None, false);
            let timer = win.set_timeout_with_callback_and_timeout_and_arguments_0(d.hold.as_ref().unchecked_ref(), HOLD_MS);
            d.hold_timer.set(timer.unwrap_or(0));
        });
        let context_menu = cb(&w, |d, e| {
            if d.touch_id.get().is_some() || now() < d.suppress_click_until.get() {
                e.prevent_default();
            }
        });
        let click_capture = cb(&w, |d, e| {
            if now() < d.suppress_click_until.get() {
                e.prevent_default();
                e.stop_propagation();
            }
        });
        let drag_start = cb(&w, |_, e| e.prevent_default());
        add(el, "pointerdown", &pointer_down, None, false);
        add(el, "touchstart", &touch_start, Some(true), false);
        add(el, "contextmenu", &context_menu, None, false);
        add(el, "click", &click_capture, None, true);
        add(el, "dragstart", &drag_start, None, false);
        if self.floating.is_some() {
            // Swallow only the click fired right after a real drag (the drop).
            let click = cb(&w, |d, e| {
                if d.floating.as_ref().is_some_and(|f| now() - f.last_drag_end.get() < CLICK_SUPPRESS_MS) {
                    e.prevent_default();
                    e.stop_propagation();
                }
            });
            add(el, "click", &click, None, false);
            click.forget();
        }
        // These live as long as the element; the closures only hold a weak
        // reference, so a removed element leaks nothing else.
        for c in [pointer_down, touch_start, context_menu, click_capture, drag_start] {
            c.forget();
        }
    }

    fn touch_move(&self, e: Event) {
        let te: &web_sys::TouchEvent = e.unchecked_ref();
        let list = te.touches();
        let touch = touches(&list).find(|t| Some(t.identifier()) == self.touch_id.get());
        let Some(t) = touch.filter(|_| list.length() == 1 && e.cancelable()) else { return self.cancel() };
        let xy = (t.client_x() as f64, t.client_y() as f64);
        if !self.touch_active.get() {
            let s = self.touch_start.get();
            if (xy.0 - s.0).hypot(xy.1 - s.1) > HOLD_SLOP {
                self.cancel();
            }
            return;
        }
        e.prevent_default();
        self.drag_move(xy, &e);
    }

    fn reset_gesture(&self) {
        let win = window();
        win.clear_timeout_with_handle(self.hold_timer.replace(0));
        self.pointer_id.set(None);
        self.touch_id.set(None);
        self.touch_active.set(false);
        let _ = self.el.class_list().remove_1("touch-drag-ready");
        let w = &self.win;
        for (event, cb) in [
            ("pointermove", &w.pointer_move),
            ("pointerup", &w.pointer_end),
            ("pointercancel", &w.pointer_end),
            ("touchstart", &w.extra_touch),
            ("touchmove", &w.touch_move),
            ("touchend", &w.touch_end),
            ("touchcancel", &w.touch_end),
            ("blur", &w.cancel),
        ] {
            let _ = win.remove_event_listener_with_callback(event, cb.as_ref().unchecked_ref());
        }
        if let Some(unlock) = self.unlock.borrow_mut().take() {
            unlock();
        }
    }

    fn cancel(&self) {
        let active = self.pointer_id.get().is_some() || self.touch_active.get();
        if self.touch_active.get() {
            self.suppress_click_until.set(now() + CLICK_SUPPRESS_MS);
        }
        if active {
            self.drag_end();
        }
        self.reset_gesture();
    }

    fn drag_start(&self, xy: (f64, f64), e: Option<&Event>) {
        self.dragging.set(true);
        self.start.set(xy);
        self.base.set(self.offset.get());
        match &self.floating {
            // No preventDefault: a plain click still follows the card's link.
            Some(f) => f.moved.set(false),
            None => {
                let _ = self.el.class_list().add_1("dragging");
                if let Some(e) = e {
                    e.prevent_default();
                }
            }
        }
    }

    fn drag_move(&self, xy: (f64, f64), e: &Event) {
        if !self.dragging.get() {
            return;
        }
        let (s, b) = (self.start.get(), self.base.get());
        let (dx, dy) = (xy.0 - s.0, xy.1 - s.1);
        if let Some(f) = &self.floating {
            // Ignore jitter so a click is not misread as a drag.
            if !f.moved.get() && dx.hypot(dy) < DRAG_THRESHOLD {
                return;
            }
            if !f.moved.replace(true) {
                let _ = self.el.class_list().add_1("dragging");
                set_style(&self.el, "cursor", "grabbing");
            }
            if !f.popped.get() {
                self.pop_out(f);
            }
            e.prevent_default();
        }
        self.offset.set((b.0 + dx, b.1 + dy));
        queue_drag_move(&self.el, b.0 + dx, b.1 + dy);
    }

    fn drag_end(&self) {
        if !self.dragging.replace(false) {
            return;
        }
        let _ = self.el.class_list().remove_1("dragging");
        let Some(f) = &self.floating else { return };
        set_style(&self.el, "cursor", "grab");
        if !f.moved.get() {
            return;
        }
        f.last_drag_end.set(now());
        // Hit testing must use the final pointer position, even when pointerup
        // arrives before the queued animation frame.
        if take_drag_move(&self.el) {
            let (x, y) = self.offset.get();
            set_style(&self.el, "transform", &format!("translate({x}px, {y}px)"));
        }
        if f.dock_on_drop && f.popped.get() && self.within_card(f) {
            self.dock(f);
        }
    }

    /// Re-anchors the element to `<body>` at the same on-screen position.
    /// Certificate icons keep their slot; blog figures leave a comment marker
    /// so the article closes up behind them.
    fn pop_out(&self, f: &Floating) {
        let el = &self.el;
        let rect = el.get_bounding_client_rect();
        let scroll = page_scroll();
        let blog = el.class_list().contains("blog-image");
        let card: Option<Element> = el.parent_element();
        if let Some(card) = &card {
            let placeholder: Node = if blog {
                document().create_comment("blog-image-origin").into()
            } else {
                let p: HtmlElement = document().create_element("div").unwrap().unchecked_into();
                p.style().set_css_text(&format!("width:{}px;height:{}px;flex:0 0 auto", rect.width(), rect.height()));
                let _ = p.set_attribute("aria-hidden", "true");
                p.into()
            };
            let _ = card.insert_before(&placeholder, Some(el));
            *f.placeholder.borrow_mut() = Some(placeholder);
        }
        let place = |scroll: (f64, f64)| {
            set_style(el, "left", &format!("{}px", rect.left() + scroll.0));
            set_style(el, "top", &format!("{}px", rect.top() + scroll.1));
        };
        for (k, v) in [("position", "absolute"), ("margin", "0")] {
            set_style(el, k, v);
        }
        place(scroll);
        set_style(el, "width", &format!("{}px", rect.width()));
        set_style(el, "height", &format!("{}px", rect.height()));
        set_style(el, "z-index", "50");
        let _ = document().body().unwrap().append_child(el);
        if let (true, Some(card)) = (blog, &card) {
            let _ = card.class_list().toggle_with_force("markdown-image-group-empty", card.children().length() == 0);
            // Collapsing the source row can trigger scroll anchoring.
            place(page_scroll());
        }
        *f.card.borrow_mut() = card;
        f.popped.set(true);
        let _ = el.set_attribute("data-floating", "1");
    }

    /// Is the element's center over its origin card?
    fn within_card(&self, f: &Floating) -> bool {
        let card = f.card.borrow();
        let Some(card) = card.as_ref().filter(|c| c.is_connected()) else { return false };
        let (c, b) = (card.get_bounding_client_rect(), self.el.get_bounding_client_rect());
        let (bx, by) = ((b.left() + b.right()) / 2.0, (b.top() + b.bottom()) / 2.0);
        if self.el.class_list().contains("blog-image") {
            // The source row collapsed; target a virtual image slot at its top.
            let width = b.width().min(c.width());
            let height = b.height() * width / b.width();
            return (bx - (c.left() + c.right()) / 2.0).abs() <= (width / 4.0).max(24.0)
                && (by - (c.top() + height / 2.0)).abs() <= (height / 4.0).max(24.0);
        }
        bx >= c.left() && bx <= c.right() && by >= c.top() && by <= c.bottom()
    }

    /// Returns the element to its slot and clears all floating state.
    fn dock(&self, f: &Floating) {
        let el = &self.el;
        take_drag_move(el);
        for p in ["position", "margin", "left", "top", "width", "height", "z-index", "transform"] {
            let _ = el.style().remove_property(p);
        }
        let _ = el.remove_attribute("data-floating");
        if let Some(card) = f.card.take() {
            let _ = card.class_list().remove_1("markdown-image-group-empty");
        }
        if let Some(p) = f.placeholder.take() {
            if let Some(parent) = p.parent_node() {
                let _ = parent.insert_before(el, Some(&p));
                let _ = parent.remove_child(&p);
            }
        }
        f.popped.set(false);
        self.offset.set((0.0, 0.0));
        schedule_all();
    }

    /// Navigation reset: restore the default position. Popped-out icons whose
    /// card is gone are discarded; the page renders a fresh one.
    fn reset(&self) {
        self.reset_gesture();
        take_drag_move(&self.el);
        self.dragging.set(false);
        let _ = self.el.class_list().remove_1("dragging");
        let Some(f) = &self.floating else {
            self.offset.set((0.0, 0.0));
            let _ = self.el.style().remove_property("transform");
            return schedule_all();
        };
        set_style(&self.el, "cursor", "grab");
        if f.popped.get() {
            let card_connected = f.card.borrow().as_ref().is_some_and(|c| c.is_connected());
            if self.el.class_list().contains("blog-image") && card_connected {
                self.dock(f);
                f.moved.set(false);
                return;
            }
            if let Some(p) = f.placeholder.take() {
                if let Some(parent) = p.parent_node() {
                    let _ = parent.remove_child(&p);
                }
            }
            f.card.take();
            self.el.remove();
            schedule_all();
        } else {
            let _ = self.el.style().remove_property("transform");
        }
        f.popped.set(false);
        f.moved.set(false);
        self.offset.set((0.0, 0.0));
    }
}

fn register(el: &HtmlElement, floating: Option<Floating>) {
    if el.get_attribute("data-draggable-init").as_deref() == Some("1") {
        return;
    }
    let _ = el.set_attribute("data-draggable-init", "1");
    let d = Drag::new(el.clone(), floating);
    DRAGGABLES.with(|r| r.borrow_mut().push(d));
}

/// Drag-to-move for the profile photo.
pub fn make_draggable(el: &HtmlElement) {
    register(el, None);
}

/// For an element nested in other content (the certificate icon in its card
/// link, a blog figure): a press below the threshold stays a click; a real
/// drag detaches it to `<body>`, and dropping it over its origin docks it.
pub fn make_floating_draggable(el: &HtmlElement) {
    register(el, Some(Floating { dock_on_drop: true, ..Default::default() }));
}

/// Restores every draggable and forgets those that left the DOM.
pub fn reset_all_draggables() {
    let all = DRAGGABLES.with(|r| r.borrow().clone());
    for d in &all {
        d.reset();
    }
    DRAGGABLES.with(|r| r.borrow_mut().retain(|d| d.el.is_connected()));
}
