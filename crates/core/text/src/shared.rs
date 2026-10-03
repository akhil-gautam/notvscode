use crate::Buffer;
use std::{
    cell::{Ref, RefCell, RefMut},
    rc::Rc,
};

/// One text model behind every view of a file (VS Code keeps one text model per file and one
/// editor widget per group). Headless and single-threaded: `Rc<RefCell<..>>`.
#[derive(Clone, Debug)]
pub struct SharedBuffer(Rc<RefCell<Buffer>>);

impl SharedBuffer {
    /// Wraps `buffer` and closes its implicit reader, so an undrained log cannot grow.
    pub fn new(mut buffer: Buffer) -> Self {
        buffer.close_reader(crate::buffer::IMPLICIT_READER);
        Self(Rc::new(RefCell::new(buffer)))
    }

    pub fn borrow(&self) -> Ref<'_, Buffer> {
        self.0.borrow()
    }

    pub fn borrow_mut(&self) -> RefMut<'_, Buffer> {
        self.0.borrow_mut()
    }

    /// `None` while another borrow is alive.
    pub fn try_borrow_mut(&self) -> Option<RefMut<'_, Buffer>> {
        self.0.try_borrow_mut().ok()
    }

    pub fn ptr_eq(&self, other: &SharedBuffer) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
