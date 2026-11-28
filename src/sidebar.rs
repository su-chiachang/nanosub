//! The sidebar's folder tree and its file operations: New File, New Folder, Rename, Delete
//! (to the Trash), Reveal in Finder and Copy Path from a right-click menu. The tree is read
//! from the project's file list (so `.gitignore` and the project's patterns apply), plus any
//! folder made here that has no files yet.

use super::*;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Icon, IconName};
use std::collections::{HashMap, HashSet};

/// One tree per project folder, in the order the folders were added.
pub(super) struct Sidebar {
    pub(super) folders: Vec<FolderTree>,
}

impl Sidebar {
    pub(super) fn new(roots: Vec<PathBuf>, active: Option<&Path>) -> Self {
        let folders = roots
            .into_iter()
            .map(|root| {
                let listing = tree_listing(&root);
                let mut tree = FolderTree::new(root, Vec::new(), active);
                tree.set_listing(listing);
                tree
            })
            .collect();
        Self { folders }
    }

    /// The tree whose folder holds `path` (the innermost one when folders nest).
    pub(super) fn tree_of(&mut self, path: &Path) -> Option<&mut FolderTree> {
        self.folders
            .iter_mut()
            .filter(|tree| path.starts_with(&tree.root))
            .max_by_key(|tree| tree.root.components().count())
    }

    pub(super) fn roots(&self) -> Vec<PathBuf> {
        self.folders.iter().map(|tree| tree.root.clone()).collect()
    }
}

/// A folder's files and its folders without files, both relative to it.
pub(super) type Listing = (Vec<PathBuf>, Vec<PathBuf>);

pub(super) fn tree_listing(root: &Path) -> Listing {
    let files = project_files(root);
    let dirs = empty_dirs(root, &files);
    (files, dirs)
}

pub(super) struct FolderTree {
    pub(super) root: PathBuf,
    /// What the tree was last built from, to skip rebuilding when nothing changed on disk.
    listing: Listing,
    pub(super) git: HashMap<PathBuf, GitStatus>,
    /// Every folder that contains a changed path, so a folder can show it too.
    pub(super) changed_dirs: HashSet<PathBuf>,
    /// Children of each folder (relative, "" is the root): folders first, then files, each
    /// in case-insensitive name order.
    children: HashMap<PathBuf, Vec<(PathBuf, bool)>>,
    /// Folders made with New Folder that the file list does not show (no files in them).
    extra_dirs: HashSet<PathBuf>,
    pub(super) expanded: HashSet<PathBuf>,
    pub(super) root_open: bool,
}

pub(super) struct SidebarRow {
    pub(super) depth: usize,
    pub(super) relative: PathBuf,
    pub(super) name: String,
    pub(super) is_dir: bool,
}

impl FolderTree {
    pub(super) fn new(root: PathBuf, files: Vec<PathBuf>, active: Option<&Path>) -> Self {
        let mut sidebar = Self {
            root,
            git: Default::default(),
            changed_dirs: Default::default(),
            children: Default::default(),
            listing: Default::default(),
            extra_dirs: Default::default(),
            expanded: Default::default(),
            root_open: true,
        };
        sidebar.set_files(files);
        if let Some(path) = active {
            sidebar.reveal(path);
        }
        sidebar
    }

    /// Rebuilds the tree from a fresh listing, unless it is the same as last time.
    pub(super) fn set_listing(&mut self, listing: Listing) {
        if listing == self.listing && !self.children.is_empty() {
            return;
        }
        self.listing = listing.clone();
        let (files, dirs) = listing;
        self.extra_dirs.extend(dirs);
        self.set_files(files);
    }

    /// Replaces the file list, keeping what is expanded and the extra folders (New Folder
    /// ones and folders without files) that still exist.
    pub(super) fn set_files(&mut self, files: Vec<PathBuf>) {
        let root = self.root.clone();
        self.extra_dirs.retain(|dir| root.join(dir).is_dir());
        let mut dirs: HashSet<PathBuf> = HashSet::new();
        let mut children: HashMap<PathBuf, Vec<(PathBuf, bool)>> = HashMap::new();
        let mut add_dir = |dir: &Path, children: &mut HashMap<PathBuf, Vec<(PathBuf, bool)>>| {
            for ancestor in dir.ancestors().filter(|path| !path.as_os_str().is_empty()) {
                if !dirs.insert(ancestor.to_path_buf()) {
                    break;
                }
                let parent = ancestor.parent().unwrap_or(Path::new("")).to_path_buf();
                children.entry(parent).or_default().push((ancestor.to_path_buf(), true));
            }
        };
        for dir in &self.extra_dirs {
            add_dir(dir, &mut children);
        }
        for file in files {
            let parent = file.parent().unwrap_or(Path::new("")).to_path_buf();
            add_dir(&parent, &mut children);
            children.entry(parent).or_default().push((file, false));
        }
        for list in children.values_mut() {
            list.sort_by_cached_key(|(path, is_dir)| {
                (!*is_dir, path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default())
            });
            list.dedup();
        }
        self.children = children;
    }

    /// Opens the folders down to `path` (absolute or relative to the root).
    pub(super) fn reveal(&mut self, path: &Path) {
        let relative = path.strip_prefix(&self.root).unwrap_or(path);
        if relative.is_absolute() {
            return;
        }
        self.root_open = true;
        self.expanded.extend(
            relative.ancestors().skip(1).filter(|path| !path.as_os_str().is_empty()).map(Path::to_path_buf),
        );
    }

    pub(super) fn add_folder(&mut self, relative: PathBuf) {
        self.extra_dirs.insert(relative);
    }

    /// The visible rows under the root, depth 1 and down (the root row itself is drawn apart).
    pub(super) fn rows(&self) -> Vec<SidebarRow> {
        let mut rows = Vec::new();
        if self.root_open {
            self.push_rows(Path::new(""), 1, &mut rows);
        }
        rows
    }

    fn push_rows(&self, dir: &Path, depth: usize, rows: &mut Vec<SidebarRow>) {
        for (path, is_dir) in self.children.get(dir).into_iter().flatten() {
            rows.push(SidebarRow {
                depth,
                relative: path.clone(),
                name: path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
                is_dir: *is_dir,
            });
            if *is_dir && self.expanded.contains(path) {
                self.push_rows(path, depth + 1, rows);
            }
        }
    }

    pub(super) fn set_git(&mut self, statuses: HashMap<PathBuf, GitStatus>) {
        self.changed_dirs = statuses
            .keys()
            .flat_map(|path| path.ancestors().skip(1).map(Path::to_path_buf).collect::<Vec<_>>())
            .filter(|path| !path.as_os_str().is_empty())
            .collect();
        self.git = statuses;
    }
}

/// What the name prompt does with the typed name.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum FileOp {
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
}

/// Where a typed name lands: a name or a relative path (folders on the way are made), never
/// an absolute path or one with `..`.
pub(super) fn op_target(base: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("The name is empty.".to_owned());
    }
    let relative = Path::new(name);
    if relative.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
        return Err("Type a name, or a path inside the folder without \"..\".".to_owned());
    }
    Ok(base.join(relative))
}

fn already_exists(path: &Path) -> String {
    format!("{} already exists.", path.display())
}

pub(super) fn create_file(path: &Path) -> Result<(), String> {
    if path.symlink_metadata().is_ok() {
        return Err(already_exists(path));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::OpenOptions::new().write(true).create_new(true).open(path).map(drop).map_err(|error| error.to_string())
}

pub(super) fn create_folder(path: &Path) -> Result<(), String> {
    if path.symlink_metadata().is_ok() {
        return Err(already_exists(path));
    }
    std::fs::create_dir_all(path).map_err(|error| error.to_string())
}

/// Renames or moves; refuses to replace anything, except that a change of letter case only
/// (the same file on a case-insensitive disk) goes through.
pub(super) fn rename_path(from: &Path, to: &Path) -> Result<(), String> {
    if from == to {
        return Ok(());
    }
    let same_file = |a: &Path, b: &Path| match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if to.symlink_metadata().is_ok() && !same_file(from, to) {
        return Err(already_exists(to));
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::rename(from, to).map_err(|error| error.to_string())
}

/// Moves to the Trash with macOS's `trash` command (macOS 15 and later), so Finder's Put
/// Back can restore it.
pub(super) fn move_to_trash(path: &Path) -> Result<(), String> {
    // `trash` takes no `--`; an absolute path cannot be read as an option.
    let path = &canonical(path);
    let output = std::process::Command::new("/usr/bin/trash")
        .arg(path)
        .output()
        .map_err(|error| format!("Could not run /usr/bin/trash (needs macOS 15 or later): {error}"))?;
    if output.status.success() && path.symlink_metadata().is_err() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if detail.is_empty() { "The Trash did not take it.".to_owned() } else { detail })
    }
}

/// Where `path` is after `from` moved to `to`, when it was `from` or inside it.
pub(super) fn moved_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) })
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl Nanosub {
    /// Shows the sidebar with the current project folders (kept open folders and New Folder
    /// folders of a tree that stays are carried over).
    pub(super) fn open_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active_buffer().and_then(|buffer| buffer.path.clone());
        let roots = self.project_folders();
        let mut sidebar = Sidebar::new(roots, active.as_deref());
        if let Some(old) = self.sidebar.take() {
            for old_tree in old.folders {
                if let Some(tree) = sidebar.folders.iter_mut().find(|tree| tree.root == old_tree.root) {
                    tree.expanded.extend(old_tree.expanded);
                    tree.root_open = old_tree.root_open;
                }
            }
        }
        self.sidebar = Some(sidebar);
        self.refresh_git_status(window, cx);
        cx.notify();
    }

    /// Re-reads the file lists after a change, opening the folders down to `reveal`.
    fn reload_sidebar(&mut self, reveal: Option<&Path>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sidebar) = self.sidebar.as_mut() else {
            return;
        };
        for tree in &mut sidebar.folders {
            let listing = tree_listing(&tree.root);
            tree.listing = Default::default(); // always rebuild after an operation
            tree.set_listing(listing);
        }
        if let Some(tree) = reveal.and_then(|path| sidebar.tree_of(path)) {
            tree.reveal(reveal.unwrap_or(Path::new("")));
        }
        self.refresh_git_status(window, cx);
        cx.notify();
    }

    /// The right-click menu of a sidebar row. `path` is absolute; the root has no Rename or
    /// Delete.
    pub(super) fn sidebar_menu(
        &self,
        path: PathBuf,
        is_dir: bool,
        is_root: bool,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        // Only a folder added to the project can be taken out of it.
        let removable = is_root && self.folders.contains(&path);
        self.sidebar_menu_inner(path, is_dir, is_root, removable, cx)
    }

    fn sidebar_menu_inner(
        &self,
        path: PathBuf,
        is_dir: bool,
        is_root: bool,
        removable: bool,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let this = cx.weak_entity();
        move |menu, _, _| {
            let folder = if is_dir { path.clone() } else { path.parent().map(Path::to_path_buf).unwrap_or_default() };
            let item = |label: &'static str, run: Rc<dyn Fn(&mut Nanosub, &mut Window, &mut Context<Nanosub>)>| {
                let this = this.clone();
                PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let run = run.clone();
                    this.update(cx, |this, cx| run(this, window, cx)).ok();
                })
            };
            let mut menu = menu
                .item(item("New File\u{2026}", {
                    let folder = folder.clone();
                    Rc::new(move |this, window, cx| this.start_file_op(FileOp::NewFile(folder.clone()), window, cx))
                }))
                .item(item("New Folder\u{2026}", {
                    let folder = folder.clone();
                    Rc::new(move |this, window, cx| this.start_file_op(FileOp::NewFolder(folder.clone()), window, cx))
                }));
            if !is_root {
                menu = menu
                    .separator()
                    .item(item("Rename\u{2026}", {
                        let path = path.clone();
                        Rc::new(move |this, window, cx| this.start_file_op(FileOp::Rename(path.clone()), window, cx))
                    }))
                    .item(item(if is_dir { "Delete Folder" } else { "Delete File" }, {
                        let path = path.clone();
                        Rc::new(move |this, window, cx| this.confirm_delete(path.clone(), window, cx))
                    }));
            }
            if is_root {
                menu = menu.separator().item(item("Add Folder to Project\u{2026}", Rc::new(|this, window, cx| this.add_folder_dialog(window, cx))));
                if removable {
                    menu = menu.item(item("Remove Folder from Project", {
                        let path = path.clone();
                        Rc::new(move |this, window, cx| this.remove_folder(&path, window, cx))
                    }));
                }
            }
            menu.separator()
                .item(item("Reveal in Finder", {
                    let path = path.clone();
                    Rc::new(move |_, _, _| {
                        std::process::Command::new("/usr/bin/open").arg("-R").arg(&path).spawn().map(drop).ok();
                    })
                }))
                .item(item("Copy Path", {
                    let path = path.clone();
                    Rc::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string())))
                }))
        }
    }

    /// Asks for a name in the prompt box at the top right.
    pub(super) fn start_file_op(&mut self, op: FileOp, window: &mut Window, cx: &mut Context<Self>) {
        // Paths in the title are shown from the sidebar's folder: `proj/src/`.
        let short = |path: &Path| {
            let root = self.sidebar.as_ref().and_then(|sidebar| {
                sidebar.folders.iter().filter(|tree| path.starts_with(&tree.root)).max_by_key(|tree| tree.root.components().count())
            });
            let shown = root
                .map(|tree| tree.root.as_path())
                .and_then(|root| Some(Path::new(root.file_name()?).join(path.strip_prefix(root).ok()?)))
                .unwrap_or_else(|| path.to_path_buf());
            shown.display().to_string().trim_end_matches('/').to_owned()
        };
        let (title, placeholder, value) = match &op {
            FileOp::NewFile(dir) => (format!("New file in {}/", short(dir)), "name.txt, or folder/name.txt", String::new()),
            FileOp::NewFolder(dir) => (format!("New folder in {}/", short(dir)), "folder name", String::new()),
            FileOp::Rename(path) => (
                format!("Rename {}", short(path)),
                "new name, or a path relative to its folder",
                path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
            ),
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        if !value.is_empty() {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        let subscription = cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                let name = input.read(cx).value().to_string();
                this.close_goto(window, cx);
                this.finish_file_op(op.clone(), &name, window, cx);
            }
            InputEvent::Blur => this.close_goto(window, cx),
            _ => {}
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.goto = Some(GotoPrompt { input, title: Some(title), _subscription: subscription });
        cx.notify();
    }

    pub(super) fn finish_file_op(&mut self, op: FileOp, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let result = match &op {
            FileOp::NewFile(dir) => op_target(dir, name).and_then(|target| create_file(&target).map(|()| target)),
            FileOp::NewFolder(dir) => op_target(dir, name).and_then(|target| create_folder(&target).map(|()| target)),
            FileOp::Rename(path) => {
                let base = path.parent().unwrap_or(Path::new("/"));
                op_target(base, name).and_then(|target| {
                    let from = canonical(path);
                    rename_path(path, &target).map(|()| (from, target)).map(|(from, target)| {
                        self.retarget_buffers(&from, &canonical(&target), window, cx);
                        target
                    })
                })
            }
        };
        let target = match result {
            Ok(target) => target,
            Err(detail) => {
                let what = match op {
                    FileOp::NewFile(_) => "Could not create the file",
                    FileOp::NewFolder(_) => "Could not create the folder",
                    FileOp::Rename(_) => "Could not rename",
                };
                show_error(window, what, &detail, cx);
                return;
            }
        };
        if let (FileOp::NewFolder(_), Some(tree)) = (&op, self.sidebar.as_mut().and_then(|sidebar| sidebar.tree_of(&target)))
            && let Ok(relative) = target.strip_prefix(&tree.root).map(Path::to_path_buf)
        {
            tree.add_folder(relative.clone());
            tree.expanded.insert(relative);
        }
        self.reload_sidebar(Some(&target), window, cx);
        if matches!(op, FileOp::NewFile(_)) {
            self.open_paths(vec![target], window, cx);
        }
    }

    /// Tabs showing `from` or a file inside it now show the same file under `to`.
    fn retarget_buffers(&mut self, from: &Path, to: &Path, window: &mut Window, cx: &mut Context<Self>) {
        for index in 0..self.buffers.len() {
            let Some(new_path) = self.buffers[index].path.as_deref().and_then(|path| moved_path(path, from, to)) else {
                continue;
            };
            if self.buffers[index].huge.is_some() {
                // The viewer maps the file by path: open it again under the new one.
                if let Ok(mut buffer) = self.make_huge_buffer(new_path.clone(), window, cx) {
                    buffer.id = self.buffers[index].id;
                    self.buffers[index] = buffer;
                }
            } else {
                let language = self.buffers[index].syntax.clone().unwrap_or_else(|| language_for(&new_path));
                self.buffers[index].editor.update(cx, |editor, cx| {
                    if editor.language_name().as_ref() != language {
                        editor.set_highlighter(language, cx);
                    }
                });
                self.buffers[index].stamp = disk_stamp(&new_path);
                self.buffers[index].path = Some(new_path);
            }
            if Some(index) == self.active_index() {
                window.set_window_title(&self.buffers[index].window_title());
            }
        }
        cx.notify();
    }

    fn confirm_delete(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let message = format!("Move \u{201c}{name}\u{201d} to the Trash?");
        let detail = if path.is_dir() {
            "The folder and everything in it go to the Trash; Finder's Put Back restores them."
        } else {
            "Finder's Put Back restores it."
        };
        let receiver = window.prompt(PromptLevel::Warning, &message, Some(detail), &["Move to Trash", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if receiver.await != Ok(0) {
                return;
            }
            this.update_in(cx, |this, window, cx| this.delete_path(&path, window, cx)).ok();
        })
        .detach();
    }

    pub(super) fn delete_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let gone = canonical(path);
        if let Err(detail) = move_to_trash(path) {
            show_error(window, &format!("Could not move {} to the Trash", path.display()), &detail, cx);
            return;
        }
        // Clean tabs of what went away close; tabs with unsaved changes stay open.
        for index in (0..self.buffers.len()).rev() {
            let buffer = &self.buffers[index];
            if !buffer.dirty && buffer.path.as_deref().is_some_and(|open| open.starts_with(&gone)) {
                self.remove_buffer(index, window, cx);
            }
        }
        self.reload_sidebar(None, window, cx);
    }

    pub(super) fn render_sidebar_panel(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let sidebar = self.sidebar.as_ref()?;
        let this = cx.entity();
        let active_path = self.active_buffer().and_then(|buffer| buffer.path.clone());
        let dark = cx.theme().is_dark();
        let muted = cx.theme().muted_foreground;
        let row_base = |id: ElementId, depth: usize| {
            div()
                .id(id)
                .h(px(22.0))
                .flex()
                .items_center()
                .gap(px(5.0))
                .pr(px(8.0))
                .pl(px(6.0 + 14.0 * depth as f32))
                .whitespace_nowrap()
                .cursor_pointer()
                .text_size(px(12.5))
                .hover(|style| style.bg(cx.theme().border))
        };
        let chevron = |open: bool| {
            Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size(px(12.0)).text_color(muted)
        };
        let spacer = || div().w(px(12.0)).flex_none();

        let mut children: Vec<AnyElement> = Vec::new();
        for (folder_index, tree) in sidebar.folders.iter().enumerate() {
            let root = tree.root.clone();
            let root_name = root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.display().to_string());
            // Ids carry the folder's index: the context menu keeps its state by element id.
            let root_row = row_base(ElementId::Name(format!("sidebar-root-{folder_index}").into()), 0)
                .child(chevron(tree.root_open))
                .child(Icon::new(if tree.root_open { IconName::FolderOpen } else { IconName::Folder }).size(px(14.0)).text_color(muted))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(root_name))
                .on_click({
                    let (this, root) = (this.clone(), root.clone());
                    move |_, _, cx| {
                        this.update(cx, |this, cx| {
                            if let Some(tree) = this.sidebar.as_mut().and_then(|sidebar| sidebar.folders.iter_mut().find(|tree| tree.root == root)) {
                                tree.root_open = !tree.root_open;
                            }
                            cx.notify();
                        })
                    }
                })
                .context_menu(self.sidebar_menu(root.clone(), true, true, cx));
            children.push(root_row.into_any_element());

            let row_id: SharedString = format!("sidebar-row-{folder_index}").into();
            for (index, row) in tree.rows().into_iter().enumerate() {
                let this = this.clone();
                let full_path = root.join(&row.relative);
                let is_active = !row.is_dir && active_path.as_deref() == std::fs::canonicalize(&full_path).ok().as_deref();
                let open = row.is_dir && tree.expanded.contains(&row.relative);
                let status = tree.git.get(&row.relative).copied();
                let tint = status.map(|status| status.color(dark)).or_else(|| {
                    (row.is_dir && tree.changed_dirs.contains(&row.relative)).then(|| GitStatus::Modified.color(dark))
                });
                let icon = if row.is_dir {
                    if open { IconName::FolderOpen } else { IconName::Folder }
                } else {
                    IconName::File
                };
                let (relative, is_dir, root) = (row.relative.clone(), row.is_dir, root.clone());
                let menu = self.sidebar_menu(full_path.clone(), is_dir, false, cx);
                let element = row_base((row_id.clone(), index).into(), row.depth)
                    .when(is_active, |row| row.bg(cx.theme().border))
                    .child(if is_dir { chevron(open).into_any_element() } else { spacer().into_any_element() })
                    .child(Icon::new(icon).size(px(14.0)).text_color(tint.unwrap_or(muted)))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .when_some(tint, |name, color| name.text_color(color))
                            .child(row.name),
                    )
                    .children(status.map(|status| {
                        div().text_size(px(11.0)).text_color(status.color(dark)).child(status.badge())
                    }))
                    .on_click(move |_, window, cx| {
                        let relative = relative.clone();
                        let full_path = full_path.clone();
                        this.update(cx, |this, cx| {
                            if is_dir {
                                if let Some(tree) = this.sidebar.as_mut().and_then(|sidebar| sidebar.folders.iter_mut().find(|tree| tree.root == root))
                                    && !tree.expanded.remove(&relative)
                                {
                                    tree.expanded.insert(relative);
                                }
                                cx.notify();
                            } else {
                                this.open_paths(vec![full_path], window, cx);
                            }
                        });
                    })
                    .context_menu(menu);
                children.push(element.into_any_element());
            }
        }

        Some(
            div()
                .id("sidebar")
                .w(px(self.sidebar_width))
                .h_full()
                .flex_none()
                .overflow_y_scroll()
                .pb(px(4.0))
                .bg(cx.theme().tab_bar)
                .border_r_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .px(px(10.0))
                        .pt(px(8.0))
                        .pb(px(4.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(muted)
                        .child("FOLDERS"),
                )
                .children(children),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nanosub-sidebar-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        canonical(&dir)
    }

    #[core::prelude::v1::test]
    fn tree_lists_folders_first_and_follows_expansion() {
        let files = ["b.txt", "A.txt", "src/main.rs", "src/util/x.rs", ".gitignore"].map(PathBuf::from).to_vec();
        let mut sidebar = FolderTree::new(PathBuf::from("/p"), files, Some(Path::new("/p/src/main.rs")));
        let names = |sidebar: &FolderTree| sidebar.rows().iter().map(|row| (row.depth, row.name.clone())).collect::<Vec<_>>();
        assert_eq!(
            names(&sidebar),
            vec![(1, "src".into()), (2, "util".into()), (2, "main.rs".into()), (1, ".gitignore".into()), (1, "A.txt".into()), (1, "b.txt".into())]
        );
        sidebar.expanded.remove(Path::new("src"));
        assert_eq!(names(&sidebar).len(), 4);
        sidebar.add_folder(PathBuf::from("empty"));
        sidebar.root = PathBuf::from("/"); // add_folder keeps only folders that exist
        sidebar.set_files(vec![PathBuf::from("a")]);
        assert!(sidebar.rows().iter().all(|row| row.name != "empty"));
        sidebar.root_open = false;
        assert!(sidebar.rows().is_empty());
    }

    #[core::prelude::v1::test]
    fn new_folders_without_files_still_show() {
        let root = scratch("extra");
        std::fs::create_dir_all(root.join("new/deeper")).unwrap();
        let mut sidebar = FolderTree::new(root.clone(), vec![PathBuf::from("z.txt")], None);
        sidebar.add_folder(PathBuf::from("new/deeper"));
        sidebar.set_files(vec![PathBuf::from("z.txt")]);
        sidebar.reveal(&root.join("new/deeper/x"));
        let rows: Vec<_> = sidebar.rows().into_iter().map(|row| (row.name, row.is_dir)).collect();
        assert_eq!(rows, vec![("new".into(), true), ("deeper".into(), true), ("z.txt".into(), false)]);
        std::fs::remove_dir_all(root).ok();
    }

    #[core::prelude::v1::test]
    fn a_fresh_listing_brings_outside_changes_and_keeps_open_folders() {
        let root = scratch("listing");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), "a").unwrap();
        let mut tree = FolderTree::new(root.clone(), Vec::new(), Some(&root.join("src/a.rs")));
        tree.set_listing(tree_listing(&root));
        let names = |tree: &FolderTree| tree.rows().into_iter().map(|row| row.name).collect::<Vec<_>>();
        assert_eq!(names(&tree), vec!["src", "a.rs"]);
        // Made outside nanosub: a file, and an empty folder.
        std::fs::write(root.join("src/b.rs"), "b").unwrap();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        tree.set_listing(tree_listing(&root));
        assert_eq!(names(&tree), vec!["docs", "src", "a.rs", "b.rs"], "src stays open");
        // Deleted outside: both go.
        std::fs::remove_file(root.join("src/a.rs")).unwrap();
        std::fs::remove_dir(root.join("docs")).unwrap();
        tree.set_listing(tree_listing(&root));
        assert_eq!(names(&tree), vec!["src", "b.rs"]);
        std::fs::remove_dir_all(root).ok();
    }

    #[core::prelude::v1::test]
    fn names_stay_inside_the_folder() {
        let base = Path::new("/p/src");
        assert_eq!(op_target(base, " a.rs ").unwrap(), PathBuf::from("/p/src/a.rs"));
        assert_eq!(op_target(base, "x/y.rs").unwrap(), PathBuf::from("/p/src/x/y.rs"));
        assert!(op_target(base, "").is_err());
        assert!(op_target(base, "../a").is_err());
        assert!(op_target(base, "/etc/a").is_err());
        assert!(op_target(base, "./a").is_err());
    }

    #[core::prelude::v1::test]
    fn create_rename_and_refuse_to_overwrite() {
        let root = scratch("ops");
        let file = root.join("deep/new.txt");
        create_file(&file).unwrap();
        assert!(file.is_file());
        assert!(create_file(&file).is_err());
        create_folder(&root.join("dir")).unwrap();
        assert!(create_folder(&root.join("dir")).is_err());
        std::fs::write(root.join("other.txt"), "o").unwrap();
        assert!(rename_path(&file, &root.join("other.txt")).is_err());
        assert_eq!(std::fs::read_to_string(root.join("other.txt")).unwrap(), "o");
        rename_path(&file, &root.join("dir/moved.txt")).unwrap();
        assert!(root.join("dir/moved.txt").is_file() && !file.exists());
        // A change of case only, on a case-insensitive disk, is the same file.
        rename_path(&root.join("dir/moved.txt"), &root.join("dir/Moved.txt")).unwrap();
        assert!(std::fs::read_dir(root.join("dir")).unwrap().flatten().any(|entry| entry.file_name() == "Moved.txt"));
        std::fs::remove_dir_all(root).ok();
    }

    #[core::prelude::v1::test]
    fn moved_paths_follow_their_folder() {
        let (from, to) = (Path::new("/p/old"), Path::new("/p/new"));
        assert_eq!(moved_path(Path::new("/p/old"), from, to), Some(PathBuf::from("/p/new")));
        assert_eq!(moved_path(Path::new("/p/old/a/b.rs"), from, to), Some(PathBuf::from("/p/new/a/b.rs")));
        assert_eq!(moved_path(Path::new("/p/older.rs"), from, to), None);
    }
}
