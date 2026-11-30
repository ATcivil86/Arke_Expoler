//! Drag to reorder, as the sidebar's favorites do: the item taken leaves its place empty while a
//! copy of it follows the pointer, the others slide to their new places as the order changes
//! under the drag ([`crate::motion::Flip`]), and the order is the list's own from the first move.
//!
//! The owner keeps a [`Reorder`] for the list and:
//! - calls [`Reorder::frame`] once a frame, before the items are built;
//! - draws each item through [`Reorder::item`], styled with [`draggable`];
//! - calls [`Reorder::lift`] as a drag starts (in `on_drag`) and [`Reorder::moving`] just before
//!   it changes the order under the drag.

use std::cell::RefCell;
use std::hash::Hash;
use std::rc::Rc;

use gpui::{AnyElement, Styled};

use crate::motion::Flip;

/// One list's drag to reorder: which item is lifted, and the slides of the others.
pub struct Reorder<K> {
    flip: Rc<Flip<K>>,
    lifted: RefCell<Option<K>>,
}

impl<K> Default for Reorder<K> {
    fn default() -> Self {
        Self {
            flip: Rc::new(Flip::default()),
            lifted: RefCell::new(None),
        }
    }
}

impl<K: Eq + Hash + Clone + 'static> Reorder<K> {
    /// A drag of item `key` starts: its place stays empty, the items note where they are drawn.
    pub fn lift(&self, key: K) {
        self.flip.start();
        *self.lifted.borrow_mut() = Some(key);
    }

    /// Once a frame, before the items are built. `dragging`: a drag is still going on (once it
    /// isn't, the lifted item is put back and the slides still running finish).
    pub fn frame(&self, dragging: bool) {
        if !dragging && self.lifted.borrow_mut().take().is_some() {
            self.flip.stop();
        }
        self.flip.frame();
    }

    /// Whether item `key` is the one being dragged.
    pub fn is_lifted(&self, key: &K) -> bool {
        self.lifted.borrow().as_ref() == Some(key)
    }

    /// The order is about to change under the drag: the items that move slide from where they
    /// are drawn now.
    pub fn moving(&self) {
        self.flip.moved();
    }

    /// `item`, known as `key`, drawn where it slides to.
    pub fn item(&self, key: K, item: AnyElement) -> AnyElement {
        self.flip.row(key, item)
    }
}

/// Styles an item that drags to reorder: the hand at rest, as on the favorites tiles, and its
/// place left empty while it is `lifted` (the copy under the pointer stands in for it).
///
/// The hand, not a grab cursor: Windows has none of its own, and GPUI draws its open and closed
/// hands as the plain arrow there.
pub fn draggable<E: Styled>(el: E, lifted: bool) -> E {
    let el = el.cursor_pointer();
    if lifted { el.invisible() } else { el }
}
