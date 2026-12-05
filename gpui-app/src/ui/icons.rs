//! The 16×16 stroke icons of src/categories.ts and the window buttons, served from memory as SVG files.
use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

/// Path data of each category's icon, by id (src/categories.ts).
const CATEGORY_ICONS: [&str; 10] = [
    "M5 3.5v9l7.5-4.5z",
    "M2.5 12.5l3.5-4.5 2.5 3 2-2.5 3 4M2.5 3.5h11v9h-11zM10.5 6.5h.01",
    "M4 2.5h5.5l2.5 2.5v8.5h-8zM6 8h4M6 10.5h4",
    "M6 4.5l-3.5 3.5 3.5 3.5M10 4.5l3.5 3.5-3.5 3.5",
    "M8 2v12M2 8h12M4 4l8 8M12 4l-8 8",
    "M3 3h4v4h-4zM9 3h4v4h-4zM3 9h4v4h-4zM9 9h4v4h-4z",
    "M3 4c0-2 10-2 10 0v8c0 2-10 2-10 0zM3 4c0 2 10 2 10 0M3 8c0 2 10 2 10 0",
    "M2.5 5l5.5-2.5 5.5 2.5v6l-5.5 2.5-5.5-2.5zM2.5 5l5.5 2.5 5.5-2.5M8 7.5v6",
    "M8 5.5a2.5 2.5 0 100 5 2.5 2.5 0 000-5zM8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M3.4 12.6l1.4-1.4M11.2 4.8l1.4-1.4",
    "M4 2.5h5.5l2.5 2.5v8.5h-8z",
];
const FOLDER_ICON: &str = "M2 4.5h4.5l1.5 1.5h6v7h-12z";

/// Asset path of a row's icon.
pub fn row_icon(cat: u8, is_dir: bool) -> SharedString {
    if is_dir {
        "folder.svg".into()
    } else {
        format!("cat/{}.svg", cat.min(9)).into()
    }
}

fn stroke_svg(view: u32, d: &str, width: f32) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {view} {view}"><path d="{d}" fill="none" stroke="black" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
    )
}

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let svg = match path {
            "folder.svg" => stroke_svg(16, FOLDER_ICON, 1.4),
            "chevron.svg" => stroke_svg(10, "M2 3.5l3 3 3-3", 1.4),
            "search.svg" => r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="7" cy="7" r="4.5" fill="none" stroke="black" stroke-width="1.5"/><path d="M10.5 10.5l3 3" stroke="black" stroke-width="1.5" stroke-linecap="round"/></svg>"#.to_string(),
            "win/min.svg" => stroke_svg(10, "M0 5h10", 1.),
            "win/max.svg" => stroke_svg(10, "M.5 .5h9v9h-9z", 1.),
            "win/close.svg" => stroke_svg(10, "M0 0l10 10M10 0l-10 10", 1.),
            p => match p.strip_prefix("cat/").and_then(|s| s.strip_suffix(".svg")).and_then(|n| n.parse::<usize>().ok()) {
                Some(id) if id < CATEGORY_ICONS.len() => stroke_svg(16, CATEGORY_ICONS[id], 1.4),
                _ => return Ok(None),
            },
        };
        Ok(Some(Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
