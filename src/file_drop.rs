//! Windows OLE drop targets for the desktop groups and the organizer. OLE
//! can reenter the message loop. Share only the last presented hit list,
//! and dispatch the actual open through the ordinary UI event queue.
use crate::{
    native,
    view::{self, Hit},
};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use windows::{
    core::{implement, ComObject, Ref, Result},
    Win32::{
        Foundation::{E_POINTER, HWND, POINT, POINTL},
        Graphics::Gdi::ScreenToClient,
        System::{Com::*, Ole::*, SystemServices::MODIFIERKEYS_FLAGS},
        UI::{
            HiDpi::GetDpiForWindow,
            Shell::{DragQueryFileW, HDROP},
        },
    },
};

pub fn client_point(hwnd: HWND, mut pt: POINT) -> Option<[f32; 2]> {
    unsafe {
        ScreenToClient(hwnd, &mut pt).as_bool().then(|| {
            let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.;
            [pt.x as f32 / scale, pt.y as f32 / scale]
        })
    }
}

fn format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

// Read paths only on release. Bound the total to one Windows command line
// and reject an invalid selection as a whole, never silently truncate it.
fn paths(data: &IDataObject) -> Option<Vec<String>> {
    struct Medium(STGMEDIUM);
    impl Drop for Medium {
        fn drop(&mut self) {
            unsafe { ReleaseStgMedium(&mut self.0) }
        }
    }
    unsafe {
        let medium = Medium(data.GetData(&format()).ok()?);
        if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
            return None;
        }
        let drop = HDROP(medium.0.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        if !(1..=32767 / 3).contains(&count) {
            return None;
        }
        let mut remaining = 32767u32;
        (0..count)
            .map(|index| {
                let len = DragQueryFileW(drop, index, None);
                remaining = remaining.checked_sub(len)?.checked_sub(3)?;
                let mut buf = vec![0; len as usize + 1];
                if len == 0 || DragQueryFileW(drop, index, Some(&mut buf)) != len {
                    return None;
                }
                String::from_utf16(&buf[..len as usize]).ok()
            })
            .collect()
    }
}

pub struct Registration(ComObject<Site>);
impl Registration {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let site = ComObject::new(Site {
            hwnd,
            hits: RefCell::default(),
            files: Cell::new(false),
            hover: RefCell::default(),
        });
        unsafe { RegisterDragDrop(hwnd, &site.to_interface::<IDropTarget>())? };
        Ok(Self(site))
    }
    pub fn present(&self, hits: &Rc<Vec<Hit>>) {
        self.0.hits.replace(hits.clone());
    }
    #[cfg(test)]
    pub fn target(&self) -> IDropTarget {
        self.0.to_interface()
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.0.hits.take();
        self.0.leave();
        unsafe {
            let _ = RevokeDragDrop(self.0.hwnd);
        }
    }
}

#[implement(IDropTarget)]
struct Site {
    hwnd: HWND,
    hits: RefCell<Rc<Vec<Hit>>>,
    files: Cell<bool>,
    hover: RefCell<Option<String>>,
}

impl Site {
    fn highlight(&self, id: Option<&str>) {
        if self.hover.borrow().as_deref() != id {
            self.hover.replace(id.map(str::to_owned));
            native::event(self.hwnd, json!({"cmd":"fileHover", "id":id}));
        }
    }
    fn leave(&self) {
        self.files.set(false);
        self.highlight(None);
    }
    fn update(&self, pt: &POINTL, effect: &mut DROPEFFECT) {
        // Never negotiate MOVE. Explorer must keep the original files.
        let allowed = *effect;
        *effect = DROPEFFECT_NONE;
        let point = client_point(self.hwnd, POINT { x: pt.x, y: pt.y });
        let hits = self.hits.borrow();
        let target = point
            .and_then(|p| view::hit_at(&hits, p))
            .filter(|hit| self.files.get() && hit.accepts_files);
        if let Some(hit) = target {
            for choice in [DROPEFFECT_LINK, DROPEFFECT_COPY] {
                if allowed.0 & choice.0 != 0 {
                    *effect = choice;
                    self.highlight(Some(&hit.id));
                    return;
                }
            }
        }
        self.highlight(None);
    }
}

impl IDropTarget_Impl for Site_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.files.set(
            data.as_ref()
                .is_some_and(|d| unsafe { d.QueryGetData(&format()).is_ok() }),
        );
        self.DragOver(MODIFIERKEYS_FLAGS::default(), pt, effect)
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.update(pt, unsafe { effect.as_mut() }.ok_or(E_POINTER)?);
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        self.leave();
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let effect = unsafe { effect.as_mut() }.ok_or(E_POINTER)?;
        self.update(pt, effect);
        let id = self.hover.borrow().clone();
        self.leave();
        if let Some(id) = id {
            let files = data.as_ref().and_then(paths);
            if files.is_none() {
                *effect = DROPEFFECT_NONE;
            }
            native::event(
                self.hwnd,
                json!({"cmd":"openFiles", "id":id, "files":files}),
            );
        }
        Ok(())
    }
}
