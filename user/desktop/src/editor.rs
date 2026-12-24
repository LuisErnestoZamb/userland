//! Fixed-capacity gap-buffer editor with bounded Open/Save-As dialogs.
//!
//! `/NOTES.TXT` remains the default document. Ctrl+O opens a `/DOC` listing
//! (syscall 15) or any typed absolute path; Ctrl+S saves and Ctrl+A opens Save
//! As. Saving is explicit on Esc and automatic when the tab manager leaves this
//! tab. Files larger than the document cap open read-only: a later save can
//! therefore never silently truncate bytes that were not loaded.

use userlib as sys;

use crate::dialog::{PATH_CAP, PathInput};
use crate::util::{ATTR_INVERSE, ATTR_TEXT, ATTR_TITLE, Screen, append};

const DOC_CAP: usize = 8192;
const MAX_LINES: usize = 160;
const GUTTER: u16 = 5;
const DEFAULT_PATH: &[u8] = b"/NOTES.TXT";
/// `DEFAULT_PATH` padded into the fixed `PATH_CAP` buffer so `Editor::new`
/// stays `const` (no-alloc rule: the buffer is static, never boxed).
const DEFAULT_PATH_BUF: [u8; PATH_CAP] = {
    let mut buf = [0u8; PATH_CAP];
    let mut i = 0;
    while i < DEFAULT_PATH.len() {
        buf[i] = DEFAULT_PATH[i];
        i += 1;
    }
    buf
};
const DOC_DIR: &[u8] = b"/DOC";
const LIST_CAP: usize = 8;
const CTRL_A: i64 = 0x01; // Save As.
const CTRL_O: i64 = 0x0f; // Open.
const CTRL_S: i64 = 0x13; // Save.

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Edit,
    Open,
    SaveAs,
}

#[derive(Clone, Copy)]
struct DirEntry {
    name: [u8; sys::DIRENT_NAME],
    len: usize,
}

impl DirEntry {
    const fn empty() -> Self {
        Self {
            name: [b' '; sys::DIRENT_NAME],
            len: 0,
        }
    }

    fn name(&self) -> &[u8] {
        &self.name[..self.len]
    }
}

struct Gap {
    data: [u8; DOC_CAP],
    gap_start: usize,
    gap_end: usize,
}

impl Gap {
    const fn new() -> Self {
        Self {
            data: [b' '; DOC_CAP],
            gap_start: 0,
            gap_end: DOC_CAP,
        }
    }

    fn len(&self) -> usize {
        self.gap_start + (DOC_CAP - self.gap_end)
    }

    fn load(&mut self, bytes: &[u8]) -> bool {
        if bytes.len() > DOC_CAP {
            return false;
        }
        self.data[..bytes.len()].copy_from_slice(bytes);
        self.gap_start = bytes.len();
        self.gap_end = DOC_CAP;
        true
    }

    fn move_gap(&mut self, pos: usize) -> bool {
        if pos > self.len() {
            return false;
        }
        if pos < self.gap_start {
            let count = self.gap_start - pos;
            self.data
                .copy_within(pos..self.gap_start, self.gap_end - count);
            self.gap_start = pos;
            self.gap_end -= count;
        } else if pos > self.gap_start {
            let count = pos - self.gap_start;
            self.data
                .copy_within(self.gap_end..self.gap_end + count, self.gap_start);
            self.gap_start = pos;
            self.gap_end += count;
        }
        true
    }

    fn insert(&mut self, pos: usize, bytes: &[u8]) -> bool {
        if pos > self.len() || bytes.len() > DOC_CAP.saturating_sub(self.len()) {
            return false;
        }
        if !self.move_gap(pos) {
            return false;
        }
        self.data[pos..pos + bytes.len()].copy_from_slice(bytes);
        self.gap_start += bytes.len();
        true
    }

    fn remove(&mut self, pos: usize, count: usize) -> bool {
        if pos > self.len() || count > self.len() - pos {
            return false;
        }
        if count == 0 {
            return true;
        }
        if !self.move_gap(pos + count) {
            return false;
        }
        self.gap_start -= count;
        true
    }

    fn copy_out(&self, out: &mut [u8]) -> Option<usize> {
        let len = self.len();
        if out.len() < len {
            return None;
        }
        out[..self.gap_start].copy_from_slice(&self.data[..self.gap_start]);
        out[self.gap_start..len].copy_from_slice(&self.data[self.gap_end..]);
        Some(len)
    }
}

pub struct Editor {
    gap: Gap,
    cursor: usize,
    top: usize,
    left: usize,
    view_height: usize,
    loaded: bool,
    read_only: bool,
    dirty: bool,
    note: &'static [u8],
    path: [u8; PATH_CAP],
    path_len: usize,
    mode: Mode,
    input: PathInput,
    entries: [DirEntry; LIST_CAP],
    entry_count: usize,
    selected: usize,
    dialog_note: &'static [u8],
}

impl Editor {
    const fn new() -> Self {
        Self {
            gap: Gap::new(),
            cursor: 0,
            top: 0,
            left: 0,
            view_height: 1,
            loaded: false,
            read_only: false,
            dirty: false,
            note: b"cargando /NOTES.TXT",
            path: DEFAULT_PATH_BUF,
            path_len: DEFAULT_PATH.len(),
            mode: Mode::Edit,
            input: PathInput::new(),
            entries: [DirEntry::empty(); LIST_CAP],
            entry_count: 0,
            selected: 0,
            dialog_note: b"Enter abre | Ctrl+U limpia | Esc cancela",
        }
    }

    fn path(&self) -> &[u8] {
        &self.path[..self.path_len]
    }

    fn set_path(&mut self, path: &[u8]) -> bool {
        if !valid_path(path) || path.len() > PATH_CAP {
            return false;
        }
        self.path[..path.len()].copy_from_slice(path);
        self.path_len = path.len();
        true
    }

    /// Load `path` transactionally: the current document and its path change
    /// only after open, stat, bounded read, close and the gap copy all succeed.
    /// The initial default document may be created; Open never creates a file.
    fn load_path(&mut self, path: &[u8], create: bool) -> Result<(), i64> {
        if !valid_path(path) {
            return Err(sys::EINVAL);
        }
        let mut fd = sys::fs_open(path, sys::O_RDWR);
        let mut writable = fd > 0;
        if fd == sys::EINVAL && create {
            fd = sys::fs_open(path, sys::O_RDWR | sys::O_CREAT);
            writable = fd > 0;
        }
        if fd <= 0 {
            // A file that cannot be opened writable may still be inspected.
            // If the read-only open fails too, its errno is the one surfaced.
            fd = sys::fs_open(path, sys::O_RDONLY);
            writable = false;
        }
        if fd <= 0 {
            return Err(fd);
        }

        let mut stat = [0u8; sys::STAT_LEN];
        let stat_result = sys::fs_stat(fd, &mut stat);
        if stat_result != sys::STAT_LEN as i64 {
            let _ = sys::fs_close(fd);
            return Err(if stat_result < 0 {
                stat_result
            } else {
                sys::EINVAL
            });
        }
        let Some(size) = sys::stat_size(&stat) else {
            let _ = sys::fs_close(fd);
            return Err(sys::EINVAL);
        };
        if stat[8] != 0 {
            // Directories are listed through readdir, never loaded as files.
            let _ = sys::fs_close(fd);
            return Err(sys::EINVAL);
        }
        let temporary = stat[9] & sys::STAT_TEMPORARY != 0;
        let over_cap = size > DOC_CAP as u64;
        let scratch = scratch();
        let mut total = 0usize;
        let mut read_error = 0i64;
        while total < DOC_CAP {
            match sys::fs_read(fd, &mut scratch[total..]) {
                n if n > 0 && n as usize <= DOC_CAP - total => total += n as usize,
                0 => break,
                errno => {
                    read_error = if errno < 0 { errno } else { sys::EINVAL };
                    break;
                }
            }
        }
        let close_result = sys::fs_close(fd);
        if read_error != 0 {
            return Err(read_error);
        }
        // Not on the disk, but still a file to work on.
        let temporary = temporary || close_result == sys::EIO;
        if close_result != 0 && close_result != sys::EIO {
            return Err(close_result);
        }
        if !self.set_path(path) {
            return Err(sys::EINVAL);
        }
        if !self.gap.load(&scratch[..total]) {
            return Err(sys::ENOMEM);
        }
        self.loaded = true;
        self.read_only = !writable || over_cap;
        self.dirty = false;
        self.cursor = 0;
        self.top = 0;
        self.left = 0;
        self.note = if over_cap {
            b"archivo > 8 KiB: solo lectura"
        } else if !writable {
            b"solo lectura"
        } else if temporary {
            // For whoever reads the serial port.
            let _ = sys::write(1, b"desktop: files are temporary\n");
            b"archivo temporal: se pierde al apagar"
        } else {
            b"-- INSERT --"
        };
        Ok(())
    }

    fn load(&mut self) {
        if self.loaded {
            return;
        }
        let mut path = [0u8; PATH_CAP];
        let len = self.path_len;
        path[..len].copy_from_slice(self.path());
        let result = self.load_path(&path[..len], true);
        // A failed initial open becomes a stable read-only empty editor; an
        // explicit Ctrl+O can still choose another path.
        self.loaded = true;
        if let Err(errno) = result {
            self.read_only = true;
            self.note = errno_note(errno);
        }
    }

    fn select_entry(&mut self, index: usize) {
        if index >= self.entry_count {
            return;
        }
        self.selected = index;
        let mut path = [b' '; PATH_CAP];
        if let Some(len) = doc_entry_path(self.entries[index].name(), &mut path) {
            let _ = self.input.set(&path[..len]);
            self.dialog_note = b"Enter abre | edite la ruta | Esc cancela";
        } else {
            self.dialog_note = b"EINVAL: nombre de entrada invalido";
        }
    }

    fn refresh_entries(&mut self) {
        self.entry_count = 0;
        self.selected = 0;
        self.input.clear();
        let fd = sys::fs_open(DOC_DIR, sys::O_RDONLY);
        if fd <= 0 {
            self.dialog_note = errno_note(fd);
            return;
        }
        let mut records = [0u8; LIST_CAP * sys::DIRENT_LEN];
        let listed = sys::fs_readdir(fd, &mut records);
        let closed = sys::fs_close(fd);
        if listed < 0 {
            self.dialog_note = errno_note(listed);
            return;
        }
        if closed != 0 {
            self.dialog_note = errno_note(closed);
            return;
        }
        let bytes = listed as usize;
        if bytes > records.len() || !bytes.is_multiple_of(sys::DIRENT_LEN) {
            self.dialog_note = errno_note(sys::EINVAL);
            return;
        }
        let mut offset = 0usize;
        while offset < bytes {
            let record = &records[offset..offset + sys::DIRENT_LEN];
            offset += sys::DIRENT_LEN;
            if record[0] != 0 || self.entry_count >= LIST_CAP {
                continue;
            }
            let slot = &mut self.entries[self.entry_count];
            let Some(name) = sys::dirent_name(record, &mut slot.name) else {
                self.entry_count = 0;
                self.dialog_note = errno_note(sys::EINVAL);
                return;
            };
            slot.len = name.len();
            self.entry_count += 1;
        }
        if self.entry_count == 0 {
            self.dialog_note = b"/DOC vacio: escriba una ruta absoluta";
        } else {
            self.select_entry(0);
        }
    }

    fn begin_open(&mut self) {
        // Preserve the existing save-on-transition contract. A failed save
        // leaves the dirty document in place instead of discarding it.
        if self.dirty {
            self.save();
            if self.dirty {
                return;
            }
        }
        self.mode = Mode::Open;
        self.dialog_note = b"leyendo /DOC";
        self.refresh_entries();
    }

    fn cancel_dialog(&mut self) {
        self.mode = Mode::Edit;
        self.note = if self.read_only {
            b"solo lectura"
        } else {
            b"-- INSERT --"
        };
    }

    fn open_dialog_key(&mut self, key: i64) {
        match key {
            sys::KEY_ESC => self.cancel_dialog(),
            sys::KEY_UP => {
                let next = self.selected.saturating_sub(1);
                self.select_entry(next);
            }
            sys::KEY_DOWN | sys::KEY_TAB => {
                let next = (self.selected + 1).min(self.entry_count.saturating_sub(1));
                self.select_entry(next);
            }
            CTRL_O => self.refresh_entries(),
            sys::KEY_ENTER => {
                let mut path = [b' '; PATH_CAP];
                let Some(len) = self.input.copy_value(&mut path) else {
                    self.dialog_note = errno_note(sys::EINVAL);
                    return;
                };
                match self.load_path(&path[..len], false) {
                    Ok(()) => self.mode = Mode::Edit,
                    Err(errno) => self.dialog_note = errno_note(errno),
                }
            }
            _ => {
                let _ = self.input.key(key);
            }
        }
    }

    /// `Ok(true)` when the file is only in memory.
    fn readback_matches(path: &[u8], expected: &[u8]) -> Result<bool, i64> {
        let fd = sys::fs_open(path, sys::O_RDONLY);
        if fd <= 0 {
            return Err(fd);
        }
        let mut offset = 0usize;
        let mut chunk = [0u8; 512];
        let mut result = Ok(());
        while offset < expected.len() {
            let take = chunk.len().min(expected.len() - offset);
            match sys::fs_read(fd, &mut chunk[..take]) {
                n if n > 0 && n as usize <= take => {
                    let count = n as usize;
                    if chunk[..count] != expected[offset..offset + count] {
                        result = Err(sys::EINVAL);
                        break;
                    }
                    offset += count;
                }
                errno => {
                    result = Err(if errno < 0 { errno } else { sys::EINVAL });
                    break;
                }
            }
        }
        if result.is_ok() {
            let mut extra = [0u8; 1];
            let extra_result = sys::fs_read(fd, &mut extra);
            if extra_result != 0 {
                result = Err(if extra_result < 0 {
                    extra_result
                } else {
                    sys::EINVAL
                });
            }
        }
        let mut stat = [0u8; sys::STAT_LEN];
        if sys::fs_stat(fd, &mut stat) != sys::STAT_LEN as i64 && result.is_ok() {
            result = Err(sys::EINVAL);
        }
        let closed = sys::fs_close(fd);
        if closed != 0 && result.is_ok() {
            result = Err(closed);
        }
        result?;
        if offset == expected.len() {
            Ok(stat[9] & sys::STAT_TEMPORARY != 0)
        } else {
            Err(sys::EINVAL)
        }
    }

    /// Write and freshly read back one explicit path. Save-As uses this before
    /// changing the editor's current path, so a failure cannot strand the UI
    /// on a destination whose bytes were not verified.
    fn write_document(path: &[u8], out: &[u8]) -> Result<bool, i64> {
        if !valid_path(path) {
            return Err(sys::EINVAL);
        }
        let fd = sys::fs_open(path, sys::O_WRONLY | sys::O_CREAT | sys::O_TRUNC);
        if fd <= 0 {
            return Err(fd);
        }
        let mut written = 0usize;
        let mut write_error = 0i64;
        while written < out.len() {
            match sys::fs_write(fd, &out[written..]) {
                n if n > 0 && n as usize <= out.len() - written => written += n as usize,
                errno => {
                    write_error = if errno < 0 { errno } else { sys::EINVAL };
                    break;
                }
            }
        }
        let closed = sys::fs_close(fd);
        if write_error != 0 {
            return Err(write_error);
        }
        if closed != 0 {
            return Err(closed);
        }
        Self::readback_matches(path, out)
    }

    fn log_saved(&self) {
        // Emitted only after a fresh open and byte-exact readback. Keep the
        // default document's historic line byte-exact for desktoptest.
        let mut line = [b' '; 320];
        let mut line_len = 0usize;
        if append(&mut line, &mut line_len, b"desktop: saved ")
            && append(&mut line, &mut line_len, self.path())
            && append(&mut line, &mut line_len, b" readback=ok\n")
        {
            let _ = sys::write(1, &line[..line_len]);
        }
    }

    fn save(&mut self) {
        if !self.loaded || !self.dirty {
            return;
        }
        if self.read_only {
            self.note = b"solo lectura";
            return;
        }
        let out = scratch();
        let Some(len) = self.gap.copy_out(out) else {
            self.note = b"error interno al guardar";
            return;
        };
        match Self::write_document(self.path(), &out[..len]) {
            Ok(temporary) => {
                self.dirty = false;
                self.note = saved_note(temporary);
                self.log_saved();
            }
            Err(errno) => self.note = errno_note(errno),
        }
    }

    fn begin_save_as(&mut self) {
        if self.read_only {
            self.note = b"solo lectura: Save As rechazado";
            return;
        }
        let mut path = [0u8; PATH_CAP];
        let len = self.path_len;
        path[..len].copy_from_slice(self.path());
        if !self.input.set(&path[..len]) {
            self.note = errno_note(sys::EINVAL);
            return;
        }
        self.mode = Mode::SaveAs;
        self.dialog_note = b"Enter guarda y relee | Ctrl+U limpia | Esc cancela";
    }

    fn save_as(&mut self) {
        let mut path = [b' '; PATH_CAP];
        let Some(len) = self.input.copy_value(&mut path) else {
            self.dialog_note = errno_note(sys::EINVAL);
            return;
        };
        if !valid_path(&path[..len]) {
            self.dialog_note = errno_note(sys::EINVAL);
            return;
        }
        if self.read_only {
            // In particular, never Save-As the loaded prefix of an over-cap
            // document: that would silently turn partial data into a new file.
            self.dialog_note = b"EPERM: documento de solo lectura";
            return;
        }
        let out = scratch();
        let Some(document_len) = self.gap.copy_out(out) else {
            self.dialog_note = errno_note(sys::EINVAL);
            return;
        };
        match Self::write_document(&path[..len], &out[..document_len]) {
            Ok(temporary) => {
                if !self.set_path(&path[..len]) {
                    self.dialog_note = errno_note(sys::EINVAL);
                    return;
                }
                self.dirty = false;
                self.read_only = false;
                self.mode = Mode::Edit;
                self.note = saved_note(temporary);
                self.log_saved();
            }
            Err(errno) => self.dialog_note = errno_note(errno),
        }
    }

    fn save_as_dialog_key(&mut self, key: i64) {
        match key {
            sys::KEY_ESC => self.cancel_dialog(),
            sys::KEY_ENTER => self.save_as(),
            _ => {
                let _ = self.input.key(key);
            }
        }
    }

    fn handle_key(&mut self, key: i64) {
        self.load();
        match self.mode {
            Mode::Open => {
                self.open_dialog_key(key);
                return;
            }
            Mode::SaveAs => {
                self.save_as_dialog_key(key);
                return;
            }
            Mode::Edit => {}
        }
        if key == CTRL_O {
            self.begin_open();
            return;
        }
        if key == CTRL_A {
            self.begin_save_as();
            return;
        }
        if key == CTRL_S || key == sys::KEY_ESC {
            self.save();
            return;
        }
        if self.read_only
            && !matches!(
                key,
                sys::KEY_UP
                    | sys::KEY_DOWN
                    | sys::KEY_LEFT
                    | sys::KEY_RIGHT
                    | sys::KEY_HOME
                    | sys::KEY_END
                    | sys::KEY_PGUP
                    | sys::KEY_PGDN
            )
        {
            self.note = b"solo lectura";
            return;
        }

        let doc = scratch();
        let Some(len) = self.gap.copy_out(doc) else {
            return;
        };
        self.cursor = self.cursor.min(len);
        let count = scan_lines(&doc[..len]);
        let row = cursor_row(&doc[..len], count, self.cursor);
        let (start, end) = line_span(&doc[..len], count, row);
        let col = self.cursor.saturating_sub(start).min(end - start);

        match key {
            sys::KEY_ENTER => {
                if count >= MAX_LINES {
                    self.note = b"limite de lineas alcanzado";
                } else if self.gap.insert(self.cursor, b"\n") {
                    self.cursor += 1;
                    self.dirty = true;
                } else {
                    self.note = b"documento lleno";
                }
            }
            sys::KEY_BACKSPACE => {
                if self.cursor > 0 && self.gap.remove(self.cursor - 1, 1) {
                    self.cursor -= 1;
                    self.dirty = true;
                }
            }
            sys::KEY_DELETE => {
                if self.cursor < len && self.gap.remove(self.cursor, 1) {
                    self.dirty = true;
                }
            }
            sys::KEY_LEFT => self.cursor = self.cursor.saturating_sub(1),
            sys::KEY_RIGHT => self.cursor = (self.cursor + 1).min(len),
            sys::KEY_HOME => self.cursor = start,
            sys::KEY_END => self.cursor = end,
            sys::KEY_UP => {
                if row > 0 {
                    let (target_start, target_end) = line_span(&doc[..len], count, row - 1);
                    self.cursor = target_start + col.min(target_end - target_start);
                }
            }
            sys::KEY_DOWN => {
                if row + 1 < count {
                    let (target_start, target_end) = line_span(&doc[..len], count, row + 1);
                    self.cursor = target_start + col.min(target_end - target_start);
                }
            }
            sys::KEY_PGUP => {
                let target = row.saturating_sub(self.view_height.max(1));
                let (target_start, target_end) = line_span(&doc[..len], count, target);
                self.cursor = target_start + col.min(target_end - target_start);
            }
            sys::KEY_PGDN => {
                let target = (row + self.view_height.max(1)).min(count - 1);
                let (target_start, target_end) = line_span(&doc[..len], count, target);
                self.cursor = target_start + col.min(target_end - target_start);
            }
            0x20..=0x7e => {
                let byte = [key as u8];
                if self.gap.insert(self.cursor, &byte) {
                    self.cursor += 1;
                    self.dirty = true;
                } else {
                    self.note = b"documento lleno";
                }
            }
            _ => {}
        }
    }

    fn render_open_dialog(&self, screen: &Screen) {
        for y in 3..=16 {
            for x in 2..78 {
                screen.cell(x, y, b' ', if y == 3 { ATTR_TITLE } else { ATTR_TEXT });
            }
        }
        screen.text(4, 3, b" ABRIR - /DOC via readdir(15) ", ATTR_TITLE);
        for index in 0..LIST_CAP {
            let y = 5 + index as u16;
            let selected = index == self.selected && index < self.entry_count;
            let attr = if selected { ATTR_INVERSE } else { ATTR_TEXT };
            for x in 4..76 {
                screen.cell(x, y, b' ', attr);
            }
            if index < self.entry_count {
                screen.text(6, y, self.entries[index].name(), attr);
            }
        }
        self.input.render(screen, 14);
        screen.text(4, 15, self.dialog_note, ATTR_INVERSE);
        screen.text(
            4,
            16,
            b"Up/Down selecciona | Ctrl+O recarga | Esc cancela",
            ATTR_TEXT,
        );
    }

    fn render_save_as_dialog(&self, screen: &Screen) {
        for y in 3..=10 {
            for x in 2..78 {
                screen.cell(x, y, b' ', if y == 3 { ATTR_TITLE } else { ATTR_TEXT });
            }
        }
        screen.text(4, 3, b" GUARDAR COMO ", ATTR_TITLE);
        screen.text(4, 5, b"Destino absoluto (O_CREAT | O_TRUNC):", ATTR_TEXT);
        self.input.render(screen, 7);
        screen.text(4, 8, self.dialog_note, ATTR_INVERSE);
        screen.text(
            4,
            9,
            b"La ruta actual cambia solo tras releer OK",
            ATTR_TEXT,
        );
    }

    fn render(&mut self, screen: &Screen) {
        self.load();
        let doc = scratch();
        let Some(len) = self.gap.copy_out(doc) else {
            return;
        };
        self.cursor = self.cursor.min(len);
        let count = scan_lines(&doc[..len]);
        let row = cursor_row(&doc[..len], count, self.cursor);
        let (start, end) = line_span(&doc[..len], count, row);
        let col = self.cursor.saturating_sub(start).min(end - start);

        let height = (screen.rows as usize).saturating_sub(2).max(1);
        let width = (screen.cols as usize)
            .saturating_sub(GUTTER as usize)
            .max(1);
        self.view_height = height;
        if row < self.top {
            self.top = row;
        } else if row >= self.top + height {
            self.top = row + 1 - height;
        }
        if col < self.left {
            self.left = col;
        } else if col >= self.left + width {
            self.left = col + 1 - width;
        }

        for visible in 0..height {
            let y = 1 + visible as u16;
            screen.row(y, ATTR_TEXT);
            let line = self.top + visible;
            if line >= count {
                continue;
            }
            let number = line + 1;
            let mut digits = [b' '; 3];
            digits[0] = b'0' + ((number / 100) % 10) as u8;
            digits[1] = b'0' + ((number / 10) % 10) as u8;
            digits[2] = b'0' + (number % 10) as u8;
            screen.text(0, y, &digits, ATTR_TITLE);
            screen.text(3, y, b" |", ATTR_TITLE);
            let (line_start, line_end) = line_span(&doc[..len], count, line);
            let line_len = line_end - line_start;
            if self.left < line_len {
                let take = width.min(line_len - self.left);
                screen.text(
                    GUTTER,
                    y,
                    &doc[line_start + self.left..line_start + self.left + take],
                    ATTR_TEXT,
                );
            }
        }

        if row >= self.top && row < self.top + height && col >= self.left && col < self.left + width
        {
            let x = GUTTER + (col - self.left) as u16;
            let y = 1 + (row - self.top) as u16;
            let glyph = if self.cursor < end {
                doc[self.cursor]
            } else {
                b' '
            };
            screen.cell(x, y, glyph, ATTR_INVERSE);
        }

        let status_y = screen.rows.saturating_sub(1);
        screen.row(status_y, ATTR_INVERSE);
        let mut x = screen.text(0, status_y, b" Ln ", ATTR_INVERSE);
        x = screen.number(x, status_y, (row + 1) as u64, ATTR_INVERSE);
        x = screen.text(x, status_y, b", Col ", ATTR_INVERSE);
        x = screen.number(x, status_y, (col + 1) as u64, ATTR_INVERSE);
        x = screen.text(x, status_y, b" | ", ATTR_INVERSE);
        x = screen.text(x, status_y, self.note, ATTR_INVERSE);
        x = screen.text(x, status_y, b" | ", ATTR_INVERSE);
        x = screen.text(x, status_y, self.path(), ATTR_INVERSE);
        let _ = screen.text(x, status_y, b" | Ctrl+O abre", ATTR_INVERSE);
        match self.mode {
            Mode::Open => self.render_open_dialog(screen),
            Mode::SaveAs => self.render_save_as_dialog(screen),
            Mode::Edit => {}
        }
    }
}

static mut EDITOR: Editor = Editor::new();
static mut SCRATCH: [u8; DOC_CAP] = [b' '; DOC_CAP];
static mut LINE_START: [usize; MAX_LINES + 1] = [usize::MAX; MAX_LINES + 1];

fn editor() -> &'static mut Editor {
    // SAFETY: this ring-3 process is single-threaded and has one live borrow
    // of each static at a time. Syscalls never retain user references.
    unsafe { &mut *core::ptr::addr_of_mut!(EDITOR) }
}

fn scratch() -> &'static mut [u8; DOC_CAP] {
    // SAFETY: see `editor()`; the gap copy and subsequent read are sequential.
    unsafe { &mut *core::ptr::addr_of_mut!(SCRATCH) }
}

fn line_start() -> &'static mut [usize; MAX_LINES + 1] {
    // SAFETY: see `editor()`; this index is rebuilt before every use.
    unsafe { &mut *core::ptr::addr_of_mut!(LINE_START) }
}

fn scan_lines(doc: &[u8]) -> usize {
    let index = line_start();
    index[0] = 0;
    let mut count = 1usize;
    for (at, byte) in doc.iter().enumerate() {
        if *byte == b'\n' && count <= MAX_LINES {
            index[count] = at + 1;
            count += 1;
        }
    }
    count
}

fn line_span(doc: &[u8], count: usize, line: usize) -> (usize, usize) {
    let index = line_start();
    let start = index[line];
    let end = if line + 1 < count {
        index[line + 1].saturating_sub(1)
    } else {
        doc.len()
    };
    (start, end)
}

fn cursor_row(doc: &[u8], count: usize, cursor: usize) -> usize {
    let index = line_start();
    let mut row = 0usize;
    for line in 0..count {
        if index[line] <= cursor {
            row = line;
        } else {
            break;
        }
    }
    let _ = doc;
    row.min(count - 1)
}

fn saved_note(temporary: bool) -> &'static [u8] {
    if temporary {
        b"guardado en memoria: se pierde al apagar"
    } else {
        b"guardado en el disco"
    }
}

fn errno_note(errno: i64) -> &'static [u8] {
    match errno {
        sys::EIO => b"EIO: el disco no pudo guardar el archivo",
        sys::EINVAL => b"EINVAL: ruta, fd o registro invalido",
        sys::EFAULT => b"EFAULT: buffer de usuario invalido",
        sys::ENOMEM => b"ENOMEM: documento o tabla sin capacidad",
        sys::EPERM => b"EPERM: operacion de archivo denegada",
        sys::ENOSYS => b"ENOSYS: servicio de archivos ausente",
        _ => b"error de archivo no identificado",
    }
}

/// Join one readdir basename to the default directory without ever creating
/// an additional component or exceeding the bounded path buffer.
fn doc_entry_path(name: &[u8], out: &mut [u8; PATH_CAP]) -> Option<usize> {
    if name.is_empty() || name.contains(&b'/') {
        return None;
    }
    let mut len = 0usize;
    if !append(out, &mut len, DOC_DIR)
        || !append(out, &mut len, b"/")
        || !append(out, &mut len, name)
        || !valid_path(&out[..len])
    {
        return None;
    }
    Some(len)
}

/// Ring-3 mirror of `vfs::validate_path` (kernel `userland/vfs.rs`): one
/// leading `/`, graphic ASCII components, no `.`/`..`, no `//` or trailing
/// `/`, no backslash/NUL, bounded length (the kernel caps at 256, exactly
/// `PATH_CAP`). Applied before the syscall so a dialog refuses malformed
/// input in the status line; the kernel check stays authoritative — a path
/// this accepts can still be rejected there (depth/name caps), and the
/// editor surfaces that errno instead of retrying.
fn valid_path(path: &[u8]) -> bool {
    if path.is_empty() || path.len() > PATH_CAP || path[0] != b'/' {
        return false;
    }
    let mut comp = 0usize;
    let mut first = 0u8;
    let mut i = 1usize;
    while i <= path.len() {
        let at_end = i == path.len();
        if at_end || path[i] == b'/' {
            if comp == 0 {
                return false; // "//" or a trailing '/'
            }
            if comp == 1 && first == b'.' || comp == 2 && first == b'.' && path[i - 1] == b'.' {
                return false;
            }
            comp = 0;
            first = 0;
        } else {
            let b = path[i];
            if b == 0 || b == b'\\' || !(0x21..=0x7e).contains(&b) {
                return false;
            }
            if comp == 0 {
                first = b;
            }
            comp += 1;
        }
        i += 1;
    }
    true
}

/// Render the editor content into a GPUI canvas.
/// Content area only - chrome (tab strip + status bar) is handled by gpui_app.
pub fn paint_gpui(
    canvas: &mut user_gpui::Canvas<'_>,
    bounds: user_gpui::Bounds<user_gpui::Pixels>,
) {
    use user_gpui::{Point, Rect, Size, px, text, widgets};
    let ed = editor();
    ed.load();

    canvas.fill_rect(bounds, widgets::SUNKEN);

    let x0 = bounds.origin.x.0;
    let y0 = bounds.origin.y.0;
    let width = bounds.size.width.0;
    let height = bounds.size.height.0;

    // Mode caption at top
    let mode = match ed.mode {
        Mode::Edit => "EDIT",
        Mode::Open => "OPEN",
        Mode::SaveAs => "SAVE AS",
    };
    let mode_y = y0 + widgets::PAD;
    canvas.draw_text_sized(
        Point {
            x: px(x0 + widgets::PAD),
            y: px(mode_y),
        },
        mode,
        widgets::MUTED,
        widgets::SUNKEN,
        text::CAPTION_PX,
    );

    let doc = scratch();
    let Some(len) = ed.gap.copy_out(doc) else {
        return;
    };
    let len = len.min(doc.len());
    let cursor = ed.cursor.min(len);
    let count = scan_lines(&doc[..len]);
    let row = cursor_row(&doc[..len], count, cursor);

    let line_h = text::LINE_HEIGHT;
    let top_px = mode_y + 18; // CAPTION_PX line height + small gap
    let max_rows =
        ((height - (top_px - y0) - widgets::BAR_H - widgets::GAP) / line_h).max(0) as usize;
    let mut top = ed.top;
    if row < top {
        top = row;
    } else if max_rows > 0 && row >= top + max_rows {
        top = row + 1 - max_rows;
    }

    let text_x = x0 + widgets::PAD;
    for visible in 0..max_rows {
        let line = top + visible;
        if line >= count {
            break;
        }
        let (ls, le) = line_span(&doc[..len], count, line);
        let line_len = le - ls;
        let y = top_px + (visible as i32) * line_h;
        let selected = line == row;
        if selected {
            widgets::list_row(
                canvas,
                Rect {
                    origin: Point {
                        x: px(x0),
                        y: px(y),
                    },
                    size: Size {
                        width: px(width),
                        height: px(line_h),
                    },
                },
                true,
            );
        }
        let row_bg = if selected {
            widgets::ROW
        } else {
            widgets::SUNKEN
        };
        if let Ok(document) = core::str::from_utf8(&doc[ls..ls + line_len]) {
            canvas.draw_text_sized(
                Point {
                    x: px(text_x),
                    y: px(y),
                },
                document,
                widgets::TEXT,
                row_bg,
                text::BODY_PX,
            );
        }
        // Cursor on this line: a reverse-video glyph, or a caret past the end.
        if line == row {
            let col = cursor.saturating_sub(ls).min(line_len);
            let prefix = core::str::from_utf8(&doc[ls..ls + col]).unwrap_or("");
            let caret_x = text_x + canvas.measure_text(prefix, 1) as i32;
            if caret_x < x0 + width - 4 {
                if cursor < le && doc[cursor] != b' ' {
                    let mut one = [0u8; 1];
                    one[0] = doc[cursor];
                    if let Ok(s) = core::str::from_utf8(&one) {
                        canvas.draw_text_sized(
                            Point {
                                x: px(caret_x),
                                y: px(y),
                            },
                            s,
                            widgets::SUNKEN,
                            widgets::TEXT,
                            text::BODY_PX,
                        );
                    }
                } else {
                    canvas.fill_rect(
                        Rect {
                            origin: Point {
                                x: px(caret_x),
                                y: px(y + 2),
                            },
                            size: Size {
                                width: px(2),
                                height: px(line_h - 4),
                            },
                        },
                        widgets::TEXT,
                    );
                }
            }
        }
    }

    widgets::scrollbar(
        canvas,
        Rect {
            origin: Point {
                x: bounds.origin.x,
                y: px(top_px),
            },
            size: Size {
                width: bounds.size.width,
                height: px(height - (top_px - y0) - widgets::BAR_H),
            },
        },
        count.max(1),
        max_rows.max(1),
        top,
    );
}

pub fn init() {
    editor().load();
}

pub fn render(screen: &Screen) {
    editor().render(screen);
}

pub fn handle_key(key: i64) {
    editor().handle_key(key);
}

pub fn save() {
    editor().save();
}

/// Force the next render to re-read the document from the volume. The only
/// caller is `switch` when ENTERING the editor tab from another tab, and every
/// path out of the editor saves first, so the reload always reads back what
/// was just persisted and can never clobber unsaved content (a same-tab
/// "switch" never reaches this — see `main::switch`).
pub fn reload() {
    editor().loaded = false;
}

pub fn document_len() -> usize {
    editor().gap.len()
}

pub fn is_modal() -> bool {
    editor().mode != Mode::Edit
}

pub fn tab_digits() -> bool {
    let editor = editor();
    editor.mode == Mode::Edit && editor.gap.len() == 0
}
