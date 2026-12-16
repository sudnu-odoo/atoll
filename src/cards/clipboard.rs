//! Clipboard card: recent copies, newest first. Click one to copy it again.
//!
//! The clipboard is a GDK object, so listening lives here on the UI side;
//! the history rules (dedupe, limits, secrets) are in `crate::clipboard`.
//! GDK reports changes from X11's XFixes events, so this never polls.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib, Align, Label, Orientation};

use super::{control_button, empty_state};
use crate::clipboard::{preview, History, SECRET_HINT};

pub struct ClipboardCard {
    pub root: gtk::Box,
    list: gtk::Box,
    empty: gtk::Box,
    scroller: gtk::ScrolledWindow,
    clear: gtk::Button,
    history: RefCell<History>,
    clipboard: Option<gdk::Clipboard>,
}

impl ClipboardCard {
    /// `listen` is off when the feature is: then nothing is ever read.
    pub fn new(listen: bool) -> Rc<Self> {
        let root = gtk::Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(8)
            .css_classes(["card", "clipboard-card"])
            .build();
        let head = gtk::Box::builder().spacing(8).build();
        head.append(
            &Label::builder()
                .label("Recently copied")
                .css_classes(["card-heading"])
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        let clear = control_button(&["text-action"], None);
        clear.set_label("Clear");
        clear.set_tooltip_text(Some("Forget everything copied"));
        head.append(&clear);
        root.append(&head);

        let list = gtk::Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(4)
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(196)
            .build();
        root.append(&scroller);
        let empty = empty_state(
            "atoll-clipboard-symbolic",
            "Copy text anywhere and it shows up here",
        );
        root.append(&empty);

        let card = Rc::new(Self {
            root,
            list,
            empty,
            scroller,
            clear: clear.clone(),
            history: RefCell::default(),
            clipboard: gdk::Display::default().map(|d| d.clipboard()),
        });
        let weak = Rc::downgrade(&card);
        clear.connect_clicked(move |_| {
            if let Some(card) = weak.upgrade() {
                card.history.borrow_mut().clear();
                card.render();
            }
        });
        if listen && !crate::preview::active() {
            card.listen();
        }
        card.render();
        card
    }

    fn listen(self: &Rc<Self>) {
        let Some(clipboard) = &self.clipboard else {
            tracing::debug!("no display clipboard; clipboard history off");
            return;
        };
        let weak = Rc::downgrade(self);
        clipboard.connect_changed(move |cb| {
            // A password manager's copy: don't even read it.
            if cb.formats().contain_mime_type(SECRET_HINT) {
                return;
            }
            if !cb.formats().contains_type(glib::Type::STRING) {
                return; // an image or files; only text is kept
            }
            let (weak, cb) = (weak.clone(), cb.clone());
            glib::spawn_future_local(async move {
                let Ok(Some(text)) = cb.read_text_future().await else {
                    return;
                };
                if let Some(card) = weak.upgrade() {
                    if card.history.borrow_mut().push(&text) {
                        card.render();
                    }
                }
            });
        });
    }

    /// Sample entries for `ATOLL_SHOW=clipboard` screenshots.
    pub fn fill_for_debugging(self: &Rc<Self>) {
        let mut h = self.history.borrow_mut();
        for t in [
            "https://lrclib.net/api/get?track_name=Evening",
            "cargo clippy -- -D warnings",
            "fn sample(&mut self) -> Snapshot {\n    let cpu = read();\n}",
            "Meeting moved to 15:30, same room",
        ] {
            h.push(t);
        }
        drop(h);
        self.render();
    }

    fn render(self: &Rc<Self>) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        let history = self.history.borrow();
        let empty = history.is_empty();
        self.empty.set_visible(empty);
        self.scroller.set_visible(!empty);
        self.clear.set_visible(!empty);
        for (i, text) in history.items().enumerate() {
            self.list.append(&self.row(text, i == 0));
        }
    }

    fn row(self: &Rc<Self>, text: &str, current: bool) -> gtk::Widget {
        let row = control_button(&["clip-row"], None);
        row.set_halign(Align::Fill);
        if current {
            row.add_css_class("current");
        }
        let line = gtk::Box::builder().spacing(12).build();
        let label = Label::builder()
            .label(preview(text))
            .css_classes(["clip-text"])
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        line.append(&label);
        let hint = Label::builder()
            .label(if current { "On clipboard" } else { "Copy" })
            .css_classes(["clip-hint"])
            .build();
        line.append(&hint);
        row.set_child(Some(&line));
        row.set_tooltip_text(Some(&text.chars().take(400).collect::<String>()));

        let (weak, owned) = (Rc::downgrade(self), text.to_owned());
        row.connect_clicked(move |_| {
            let Some(card) = weak.upgrade() else { return };
            if let Some(cb) = &card.clipboard {
                cb.set_text(&owned);
            }
            // `changed` moves it to the top too; this is for instant feedback.
            card.history.borrow_mut().push(&owned);
            card.render();
        });

        let remove = control_button(&["round", "clip-remove"], Some("atoll-close-symbolic"));
        remove.set_tooltip_text(Some("Forget this one"));
        let (weak, owned) = (Rc::downgrade(self), text.to_owned());
        remove.connect_clicked(move |_| {
            if let Some(card) = weak.upgrade() {
                card.history.borrow_mut().remove(&owned);
                card.render();
            }
        });
        let wrap = gtk::Box::builder().spacing(4).build();
        row.set_hexpand(true);
        wrap.append(&row);
        wrap.append(&remove);
        wrap.upcast()
    }
}
