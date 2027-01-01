//! A plain window for behind a small one. Without it whatever else is open
//! shows around the small one, and gets what is pressed beside it.
//!
//! It is made when it is first needed and then stays, behind everything that
//! fills the TV. `rc.xml` sends it to the App desktop, makes it as large as
//! the TV, and lets a press on it do nothing.

use crate::error::Result;
use crate::wayland::{Arg, Conn, rd_u32};

pub const APP_ID: &str = "catostv-backdrop";

/// Dark, as CatosTV is behind its own pages.
const COLOUR: [u8; 3] = [11, 13, 20];

const COMPOSITOR: &str = "wl_compositor";
const SHELL: &str = "xdg_wm_base";
const VIEWPORTER: &str = "wp_viewporter";
const PIXEL: &str = "wp_single_pixel_buffer_manager_v1";

pub(crate) struct Backdrop {
    shell: u32,
    surface: u32,
    xdg: u32,
    toplevel: u32,
    /// Its one pixel, drawn as large as the window is.
    buffer: u32,
    viewport: u32,
    size: (i32, i32),
    /// What has to be answered.
    pings: Vec<u32>,
    configured: Option<u32>,
}

impl Backdrop {
    /// `None`: a compositor that can't do that.
    pub fn open(conn: &mut Conn, globals: &[(u32, String, u32)]) -> Result<Option<Self>> {
        let find = |name: &str| globals.iter().find(|(_, i, _)| i == name).map(|g| g.0);
        let all = [COMPOSITOR, SHELL, VIEWPORTER, PIXEL].map(find);
        let [Some(compositor), Some(shell), Some(viewporter), Some(pixel)] = all else {
            return Ok(None);
        };
        let compositor = conn.bind(compositor, COMPOSITOR, 4)?;
        let shell = conn.bind(shell, SHELL, 1)?;
        let viewporter = conn.bind(viewporter, VIEWPORTER, 1)?;
        let pixel = conn.bind(pixel, PIXEL, 1)?;
        // (A new number has to be used before the next one is.)
        let surface = conn.new_id();
        conn.send(compositor, 0, &[Arg::U(surface)])?;
        let viewport = conn.new_id();
        conn.send(viewporter, 1, &[Arg::U(viewport), Arg::U(surface)])?;
        let [r, g, b] = COLOUR.map(|c| Arg::U(u32::from(c) * 0x0101_0101));
        let buffer = conn.new_id();
        conn.send(pixel, 1, &[Arg::U(buffer), r, g, b, Arg::U(u32::MAX)])?;
        let xdg = conn.new_id();
        conn.send(shell, 2, &[Arg::U(xdg), Arg::U(surface)])?;
        let toplevel = conn.new_id();
        conn.send(xdg, 1, &[Arg::U(toplevel)])?;
        conn.send(toplevel, 2, &[Arg::S("CatosTV")])?;
        conn.send(toplevel, 3, &[Arg::S(APP_ID)])?;
        conn.send(surface, 6, &[])?;
        Ok(Some(Self {
            shell,
            surface,
            xdg,
            toplevel,
            buffer,
            viewport,
            size: (1280, 720),
            pings: Vec::new(),
            configured: None,
        }))
    }

    /// A message from the compositor.
    pub fn take(&mut self, obj: u32, op: u16, args: &[u8]) {
        let Some(n) = rd_u32(args, 0) else { return };
        match (obj, op) {
            (o, 0) if o == self.shell => self.pings.push(n),
            (o, 0) if o == self.xdg => self.configured = Some(n),
            (o, 0) if o == self.toplevel => {
                // (0: as it likes.)
                let size = (n as i32, rd_u32(args, 4).unwrap_or_default() as i32);
                if size.0 > 0 && size.1 > 0 {
                    self.size = size;
                }
            }
            // It is not to be closed.
            _ => {}
        }
    }

    pub fn answer(&mut self, conn: &mut Conn) -> Result<()> {
        for ping in self.pings.drain(..) {
            conn.send(self.shell, 3, &[Arg::U(ping)])?;
        }
        if let Some(serial) = self.configured.take() {
            let (w, h) = self.size;
            conn.send(self.xdg, 4, &[Arg::U(serial)])?;
            conn.send(self.viewport, 2, &[Arg::I(w), Arg::I(h)])?;
            conn.send(
                self.surface,
                1,
                &[Arg::U(self.buffer), Arg::I(0), Arg::I(0)],
            )?;
            conn.send(self.surface, 2, &[0, 0, w, h].map(Arg::I))?;
            conn.send(self.surface, 6, &[])?;
        }
        Ok(())
    }
}
