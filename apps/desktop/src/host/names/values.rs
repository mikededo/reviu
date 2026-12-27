use reviu_core::app::state::names::{OpenedSite, PointedName, Reading, match_warning};
use reviu_core::domain::files::FileContent;
use reviu_core::domain::names::NameAsk;
use reviu_core::domain::review::Side;
use zgx::scene::Rect;

use crate::host::{Value, as_text, one_based_index};

pub(super) fn site_value(reading: &Reading, index: usize) -> Value {
    let Some(site) = reading.sites.get(index) else {
        return Value::Nil;
    };
    let start = site.name.start as usize;
    let end = site.name.end as usize;
    Value::record([
        ("path", Value::from(site.path.as_str())),
        (
            "group",
            Value::Bool(index == 0 || reading.sites[index - 1].path != site.path),
        ),
        ("line", Value::Num(f64::from(site.line))),
        (
            "before",
            Value::from(site.text.get(..start).unwrap_or_default().trim_start()),
        ),
        (
            "name",
            Value::from(site.text.get(start..end).unwrap_or_default()),
        ),
        (
            "after",
            Value::from(site.text.get(end..).unwrap_or_default()),
        ),
        ("defines", Value::Bool(site.defines)),
    ])
}

pub(super) fn reading_value(reading: &Reading) -> Value {
    Value::record([
        ("request", Value::Num(reading.request as f64)),
        ("opened", Value::Num(reading.opened as f64)),
        ("name", Value::from(reading.query.name.as_str())),
        ("uses", Value::Bool(reading.ask() == NameAsk::Uses)),
        ("at_definition", Value::Bool(reading.at_definition)),
        ("count", Value::Num(reading.sites.len() as f64)),
        ("definitions", Value::Num(reading.definitions as f64)),
        ("selected", Value::Num((reading.selected + 1) as f64)),
        ("searching", Value::Bool(reading.searching)),
        ("capped", Value::Bool(reading.capped)),
        ("expanded", Value::Bool(reading.expanded)),
        ("notice", reading.notice.map_or(Value::Nil, Value::from)),
        (
            "warning",
            reading
                .heading
                .and_then(match_warning)
                .map_or(Value::Nil, Value::from),
        ),
        ("file", reading.file.as_ref().map_or(Value::Nil, file_value)),
    ])
}

fn file_value(file: &OpenedSite) -> Value {
    let (lines, columns, error) = match &file.content {
        Some(Ok(content)) => match content.as_ref() {
            FileContent::Text(text) => (text.line_count(), text.columns(), Value::Nil),
            _ => (
                0,
                0,
                Value::from("No se pudo leer esta versión del archivo"),
            ),
        },
        Some(Err(error)) => (0, 0, Value::from(error.as_str())),
        None => (0, 0, Value::Nil),
    };
    Value::record([
        ("request", Value::Num(file.request as f64)),
        ("path", Value::from(file.site.path.as_str())),
        ("line", Value::Num(f64::from(file.site.line))),
        ("revision", Value::from(file.revision.short().as_str())),
        ("old", Value::Bool(file.side == Side::Old)),
        ("lines", Value::Num(lines as f64)),
        ("columns", Value::Num(columns as f64)),
        ("error", error),
    ])
}

pub(super) fn name_value(
    row: usize,
    side: Option<Side>,
    version: u64,
    name: &PointedName,
    boxes: Value,
) -> Value {
    Value::record([
        ("row", Value::Num((row + 1) as f64)),
        (
            "side",
            side.map_or(Value::Nil, |side| {
                Value::from(if side == Side::Old { "old" } else { "new" })
            }),
        ),
        ("version", Value::Num(version as f64)),
        ("column", Value::Num(f64::from(name.query.column))),
        ("name", Value::from(name.query.name.as_str())),
        ("boxes", boxes),
    ])
}

pub(super) fn boxes_value(boxes: Option<Vec<Rect>>) -> Value {
    boxes.map_or(Value::Nil, |boxes| {
        Value::List(
            boxes
                .into_iter()
                .map(|area| {
                    Value::record([
                        ("x", Value::Num(f64::from(area.x))),
                        ("y", Value::Num(f64::from(area.y))),
                        ("w", Value::Num(f64::from(area.width))),
                        ("h", Value::Num(f64::from(area.height))),
                    ])
                })
                .collect::<Vec<_>>()
                .into(),
        )
    })
}

fn number(value: &Value) -> Option<f32> {
    match value {
        Value::Num(value) if value.is_finite() => Some(*value as f32),
        _ => None,
    }
}

pub(super) fn pointer(arg: &Value) -> Option<(usize, f32, f32)> {
    Some((
        one_based_index(arg.field("row")?)?,
        number(arg.field("x")?)?,
        number(arg.field("y")?)?,
    ))
}

pub(super) fn value_rect(arg: &Value) -> Option<Rect> {
    Some(Rect::new(
        number(arg.field("x")?)?,
        number(arg.field("y")?)?,
        number(arg.field("w")?)?,
        number(arg.field("h")?)?,
    ))
}

pub(super) fn read_side(value: Option<&Value>) -> Option<Side> {
    match value.and_then(as_text)? {
        "old" => Some(Side::Old),
        "new" => Some(Side::New),
        _ => None,
    }
}
