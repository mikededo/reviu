use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use zgx::canvas::{Draw, Segment};
use zgx::scene::{NodeId, NodeKind, Rect};
use zgx_script::ScriptHost;
use zgx_script::Value;
use zgx_script::testing::TestApp;

static NEXT: AtomicUsize = AtomicUsize::new(0);

pub(super) fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("reviu-visual-{label}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn mount(visual: &str, width: u32) -> (TestApp, PathBuf) {
    let dir = temp_dir("mount");
    let script = dir.join("main.luau");
    let root = format!(
        r#"
local Theme = require("@ui/ds/theme")
ui.theme.set(Theme.for_mode("dark"))
local Visual = require("@ui/guide/visual")
local width = ui.state("probe_width", 320)
local opened = ui.state("probe_opened", 0)
local visual = {visual}
return ui.column {{
	w_full = true,
	items = "start",
	gap = 0,
	bg = "$surface.base",
	ui.div {{
		id = "figure",
		w = function(): number
			return width:get()
		end,
		shrink = 0,
		Visual.view {{
			visual = visual,
			width = function(): number
				return width:get()
			end,
			on_open_image = function(index: number)
				opened:set(index)
			end,
		}},
	}},
	ui.text {{
		id = "opened",
		function(): string
			return tostring(opened:get())
		end,
	}},
}}
"#
    )
    .replace("{visual}", visual);
    std::fs::write(&script, root).expect("root script");
    let ui_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let script_for_host = script.clone();
    let ui_for_host = ui_dir.clone();
    let app = TestApp::new(move |runtime| {
        ScriptHost::new(runtime, script_for_host.clone()).package("ui", ui_for_host.clone())
    });
    app.ui.scene.borrow_mut().resize(width as f32, 12000.);
    app.host
        .set_state("probe_width", Value::Num(width as f64))
        .expect("width state");
    app.frames(3);
    (app, dir)
}

fn set_width(app: &mut TestApp, width: u32) {
    app.ui.scene.borrow_mut().resize(width as f32, 12000.);
    app.host
        .set_state("probe_width", Value::Num(width as f64))
        .expect("width state");
    app.frames(3);
}

fn text_nodes(app: &mut TestApp, root: NodeId) -> Vec<(String, Rect)> {
    app.ui.prepare_frame();
    let scene = app.ui.scene.borrow();
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match scene.kind(node) {
            NodeKind::Text { text, .. } => out.push(((**text).to_string(), scene.bounds(node))),
            NodeKind::RichText { text } => out.push((text.text().to_string(), scene.bounds(node))),
            _ => {}
        }
        for child in scene.children(node).iter().rev() {
            stack.push(*child);
        }
    }
    out
}

fn overlaps(a: Rect, b: Rect) -> bool {
    let width = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
    let height = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
    width > 0.5 && height > 0.5
}

fn check_figure(app: &mut TestApp, width: u32, label: &str) {
    assert_eq!(app.error(), None, "{label} at {width}: script error");
    let figure = app.find("figure").expect("figure root");
    let bounds = app.ui.scene.borrow().bounds(figure);
    assert!(
        (bounds.width - width as f32).abs() < 0.5,
        "{label} at {width}: figure is {} wide, expected {width}",
        bounds.width
    );
    let texts = text_nodes(app, figure);
    assert!(!texts.is_empty(), "{label} at {width}: no text");
    for (index, (text, rect)) in texts.iter().enumerate() {
        assert!(
            rect.x >= bounds.x - 0.5
                && rect.y >= bounds.y - 0.5
                && rect.x + rect.width <= bounds.x + bounds.width + 0.5
                && rect.y + rect.height <= bounds.y + bounds.height + 0.5,
            "{label} at {width}: text `{text}` (#{index}) {rect:?} lies outside {bounds:?}"
        );
    }
    for i in 0..texts.len() {
        for j in i + 1..texts.len() {
            assert!(
                !overlaps(texts[i].1, texts[j].1),
                "{label} at {width}: `{}` {:?} overlaps `{}` {:?}",
                texts[i].0,
                texts[i].1,
                texts[j].0,
                texts[j].1
            );
        }
    }
}

fn check_all_widths(visual: &str, label: &str) {
    let (mut app, dir) = mount(visual, 320);
    for width in [320, 520, 900, 1300] {
        set_width(&mut app, width);
        check_figure(&mut app, width, label);
    }
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

const FLOW_VISUAL: &str = r#"{
	type = "flow",
	graphs = {
		{
			label = "Antes",
			nodes = {
				{ id = "censo", text = "Censo de actividad", detail = "fuente" },
				{ id = "buena", text = "Fecha de alta correcta", detail = "24/11/2026", tone = "after" },
				{ id = "mala", text = "Fecha de alta anulada", detail = "1/2/2024", tone = "before" },
				{ id = "ahorro", text = "Cálculo del ahorro" },
				{ id = "texto", text = "Texto de la tarjeta" },
			},
			edges = {
				{ from = "censo", to = "buena" },
				{ from = "censo", to = "mala" },
				{ from = "buena", to = "ahorro" },
				{ from = "mala", to = "texto" },
			},
			layers = { { 0 }, { 1, 2 }, { 3, 4 } },
		},
		{
			label = "Después",
			nodes = {
				{ id = "inicio", text = "Punto de partida" },
				{ id = "ramos_a", text = "¿Reconoce todo el texto de la página?", question = true },
				{ id = "ramos_b", text = "Rama con palabras largas: electroencefalografista" },
				{ id = "ramos_c", text = "Rama de apoyo" },
				{ id = "ramos_d", text = "Otra rama" },
				{ id = "medio", text = "Resultado intermedio" },
				{ id = "final", text = "Resultado final", tone = "after" },
				{ id = "extra", text = "Comprobación adicional" },
				{ id = "cierre", text = "Cierre del flujo" },
			},
			edges = {
				{ from = "inicio", to = "ramos_a", label = "sí" },
				{ from = "inicio", to = "ramos_b", label = "no" },
				{ from = "inicio", to = "ramos_c" },
				{ from = "inicio", to = "ramos_d" },
				{ from = "ramos_a", to = "medio" },
				{ from = "medio", to = "final" },
				{ from = "final", to = "extra" },
				{ from = "extra", to = "cierre" },
			},
			layers = { { 0 }, { 1, 2, 3, 4 }, { 5 }, { 6 }, { 7, 8 } },
		},
	},
}"#;

const FLOW_CONNECTOR_VISUAL: &str = r#"{
	type = "flow",
	graphs = {
		{
			nodes = {
				{ id = "entrada", text = "Respuesta administrativa extraordinariamente detallada", detail = "electroencefalografista", tone = "before" },
				{ id = "lado_b", text = "Rama lateral" },
				{ id = "lado_c", text = "Otra rama lateral" },
				{ id = "lado_d", text = "Rama final lateral" },
				{ id = "salida", text = "Confirmación definitiva de la resolución", detail = "24/11/2026", tone = "after" },
			},
			edges = {
				{ from = "entrada", to = "salida", label = "sí" },
			},
			layers = { { 0, 1, 2, 3 }, { 4 } },
		},
	},
}"#;

const TIMELINE_VISUAL: &str = r#"{
	type = "timeline",
	events = {
		{ start = "1/2/2024", label = "Alta anulada", note = "abierta y cerrada el mismo día", tone = "before" },
		{ start = "24/11/2026", ["end"] = "30/11/2027", label = "Cuota reducida", note = "12 meses completos", tone = "after" },
		{ start = "1/12/2027", ["end"] = "30/11/2028", label = "12 meses más", note = "si se piden a tiempo" },
		{ start = "1/12/2028", label = "Fin", note = "sin más prórroga" },
		{ start = "2/1/2029", label = "Revisión", note = "con comprobación" },
		{ start = "3/2/2029", ["end"] = "4/3/2029", label = "Periodo largo", note = "con nota extensa para probar el ajuste" },
		{ start = "5/4/2029", label = "Hito siete", note = "electroencefalografista" },
		{ start = "6/5/2029", ["end"] = "7/6/2029", label = "Cierre", note = "último" },
	},
}"#;

const TIMELINE_SHORT_VISUAL: &str = r#"{
	type = "timeline",
	events = {
		{ start = "1/2/2024", label = "Alta anulada", note = "abierta y cerrada el mismo día", tone = "before" },
		{ start = "24/11/2026", ["end"] = "30/11/2027", label = "Cuota reducida", note = "12 meses completos", tone = "after" },
		{ start = "1/12/2027", ["end"] = "30/11/2028", label = "12 meses más", note = "si se piden a tiempo" },
	},
}"#;

const TABLES_SIXTEEN_VISUAL: &str = r#"{
	type = "tables",
	tables = {
		{
			name = "registro_de_actividades",
			state = "new",
			columns = {
				{ name = "identificador", note = "clave" },
				{ name = "persona", note = "quién" },
				{ name = "ejercicio", note = "año" },
				{ name = "periodo", note = "trimestre" },
				{ name = "modelo", note = "número" },
				{ name = "estado", note = "resultado" },
				{ name = "fecha_inicio", note = "alta" },
				{ name = "fecha_fin", note = "baja" },
				{ name = "importe", note = "euros" },
				{ name = "moneda", note = "tipo" },
				{ name = "origen", note = "documento" },
				{ name = "referencia", note = "localizador" },
				{ name = "comprobado", note = "sí o no" },
				{ name = "creado_en", note = "alta" },
				{ name = "actualizado_en", note = "cambio" },
				{ name = "nota_interna", note = "texto largo con electroencefalografista" },
			},
		},
		{
			name = "personas",
			state = "changed",
			columns = { { name = "id", note = "clave" }, { name = "nombre", note = "completo" } },
		},
	},
	relations = {
		{ from_table = "registro_de_actividades", from_column = "persona", to_table = "personas", label = "una persona" },
	},
}"#;

const TABLES_CYCLE_VISUAL: &str = r#"{
	type = "tables",
	tables = {
		{ name = "facturas", state = "existing", columns = { { name = "id" }, { name = "cliente_id" } } },
		{ name = "clientes", state = "existing", columns = { { name = "id" }, { name = "factura_id" } } },
		{ name = "pagos", state = "removed", columns = { { name = "id" }, { name = "factura_id", note = "electroencefalografista" } } },
	},
	relations = {
		{ from_table = "facturas", from_column = "cliente_id", to_table = "clientes", label = "cliente" },
		{ from_table = "clientes", from_column = "factura_id", to_table = "facturas", label = "factura" },
		{ from_table = "facturas", from_column = "id", to_table = "pagos" },
		{ from_table = "pagos", from_column = "factura_id", to_table = "facturas" },
	},
}"#;

const TABLE_FIVE_COLUMNS_VISUAL: &str = r#"{
	type = "table",
	columns = {
		{ title = "Regla" },
		{ title = "Antes citaba", tone = "before" },
		{ title = "Ahora cita", tone = "after" },
		{ title = "Cuándo", tone = "plain" },
		{ title = "Nota", tone = "plain" },
	},
	rows = {
		{ "Prórroga con dos modelos 303 y electroencefalografista", "Notificaciones", "Los dos 303 y el censo", "Siempre", "Con texto largo" },
		{ "Prórroga solo con el censo", "Notificaciones", "El censo", "Si falta el 130", "" },
		{ "Deudas", "Deudas", "Igual", "Consulta", "Sin cambios" },
		{ "Notificación sin abrir", "Notificaciones", "Igual", "Aviso", "Sin cambios" },
	},
}"#;

const TABLE_CODE_VISUAL: &str = r#"{
	type = "table",
	columns = {
		{ title = "Antes", tone = "before" },
		{ title = "Después", tone = "after" },
		{ title = "`iiiiiiiiiiiiiiii`" },
	},
	rows = {
		{ "`` `p-2 ${tone}` ``", "`cn('p-2', tone)`", "`a`" },
		{ "`'flex ' + tone`", "Sin arreglo: pasa a `tv()`", "" },
		{ "**`x ** 2`**", "****", "" },
		{ "`uno`\n`y otra línea`", "", "" },
	},
}"#;

const IMAGES_VISUAL: &str = r#"{
	type = "images",
	items = {
		{ label = "Antes", file = "%IMAGE%" },
		{ label = "Ahora", file = "%IMAGE%" },
		{ label = "Detalle", file = "/does/not/exist/missing.png" },
		{ label = "Final", file = "%IMAGE%" },
	},
}"#;

pub(super) const TINY_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 2, 8, 2, 0,
    0, 0, 240, 202, 234, 52, 0, 0, 0, 20, 73, 68, 65, 84, 120, 156, 99, 228, 170, 56, 193, 0, 3,
    76, 112, 22, 3, 3, 3, 0, 30, 128, 1, 78, 174, 44, 75, 165, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66,
    96, 130,
];

#[test]
fn flow_figures_fit_at_every_width() {
    check_all_widths(FLOW_VISUAL, "flow");
}

#[test]
fn timeline_figures_fit_at_every_width() {
    check_all_widths(TIMELINE_VISUAL, "timeline eight events");
    check_all_widths(TIMELINE_SHORT_VISUAL, "timeline three events");
}

#[test]
fn database_tables_fit_at_every_width() {
    check_all_widths(TABLES_SIXTEEN_VISUAL, "tables sixteen columns");
    check_all_widths(TABLES_CYCLE_VISUAL, "tables cycle");
}

#[test]
fn table_visual_fits_at_every_width() {
    check_all_widths(TABLE_FIVE_COLUMNS_VISUAL, "five column table");
    check_all_widths(TABLE_CODE_VISUAL, "table of code");
}

#[test]
fn a_table_shows_the_backticks_its_code_holds_and_keeps_its_columns_together() {
    let (mut app, dir) = mount(TABLE_CODE_VISUAL, 1300);
    assert_eq!(app.error(), None);
    let figure = app.find("figure").expect("figure root");
    let texts = text_nodes(&mut app, figure);
    let cell = |text: &str| {
        texts
            .iter()
            .find(|(drawn, _)| drawn == text)
            .unwrap_or_else(|| panic!("no cell `{text}` in {texts:?}"))
            .1
    };
    cell("`p-2 ${tone}`");
    cell("Sin arreglo: pasa a tv()");
    cell("x ** 2");
    cell("****");
    let widest = cell("'flex ' + tone");
    let call = cell("cn('p-2', tone)");
    let gap = call.x - (widest.x + widest.width);
    assert!(
        (24.0..25.0).contains(&gap),
        "the second column starts {gap} after the widest cell of the first"
    );
    assert_eq!(
        cell("iiiiiiiiiiiiiiii").height,
        cell("Antes").height,
        "a header set as code fits a line"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn image_visual_keeps_missing_files_inside_the_figure() {
    let dir = temp_dir("images");
    let png = dir.join("capture.png");
    std::fs::write(&png, TINY_PNG).expect("png");
    let visual = IMAGES_VISUAL.replace("%IMAGE%", &png.to_string_lossy());
    let (mut app, root_dir) = mount(&visual, 320);
    for width in [320, 520, 900, 1300] {
        set_width(&mut app, width);
        check_figure(&mut app, width, "images");
    }
    assert!(app.text("opened") == "0");
    app.click(r#"role:button "Ampliar captura: Antes""#);
    app.frames(1);
    assert_eq!(
        app.text("opened"),
        "1",
        "clicking an image reports its index"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root_dir);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn connector_ends_touch_the_boxes_when_text_wraps() {
    let (mut app, dir) = mount(FLOW_CONNECTOR_VISUAL, 520);
    for width in [520, 320] {
        set_width(&mut app, width);
        check_figure(&mut app, width, "flow connector");
        let source = app.bounds("guide-flow-1-entrada");
        let target = app.bounds("guide-flow-1-salida");
        assert!(
            source.height > 44.5 || target.height > 44.5,
            "at {width}: the node did not grow for wrapped text ({source:?} {target:?})"
        );
        let figure = app.find("figure").expect("figure");
        let (canvas_bounds, curve) = {
            app.ui.prepare_frame();
            let scene = app.ui.scene.borrow();
            let mut stack = vec![figure];
            let mut found = None;
            while let Some(node) = stack.pop() {
                if let NodeKind::Canvas(canvas) = scene.kind(node) {
                    for command in canvas.commands() {
                        if let Draw::Stroke { path, .. } = command {
                            let segments = path.segments();
                            if let [Segment::Move(start), Segment::Cubic(c1, c2, end)] = segments {
                                found = Some((scene.bounds(node), (*start, *c1, *c2, *end)));
                                break;
                            }
                        }
                    }
                }
                if found.is_some() {
                    break;
                }
                for child in scene.children(node).iter().rev() {
                    stack.push(*child);
                }
            }
            found.expect("a connector curve")
        };
        let (start_point, end_point) = (curve.0, curve.3);
        let start_x = canvas_bounds.x + start_point.x;
        let start_y = canvas_bounds.y + start_point.y;
        let end_x = canvas_bounds.x + end_point.x;
        let end_y = canvas_bounds.y + end_point.y;
        let horizontal = width >= 480;
        let (expected_start, expected_end) = if horizontal {
            (
                (source.x + source.width, source.y + source.height / 2.),
                (target.x, target.y + target.height / 2.),
            )
        } else {
            (
                (source.x + source.width / 2., source.y + source.height),
                (target.x + target.width / 2., target.y),
            )
        };
        assert!(
            (start_x - expected_start.0).abs() < 0.6 && (start_y - expected_start.1).abs() < 0.6,
            "at {width}: connector starts at ({start_x}, {start_y}), expected {expected_start:?}"
        );
        assert!(
            (end_x - expected_end.0).abs() < 0.6 && (end_y - expected_end.1).abs() < 0.6,
            "at {width}: connector ends at ({end_x}, {end_y}), expected {expected_end:?}"
        );
    }
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}
