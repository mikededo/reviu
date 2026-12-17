use reviu_core::domain::guide::{
    CODE_REF_LINE_LIMIT, CodeRef, CodeRefProblem, DbColumn, DbRelation, DbTable, FlowEdge,
    FlowGraph, FlowNode, FlowVisual, GUIDE_SCHEMA, Guide, GuideDraft, GuideImage, GuideProblem,
    GuideSource, ImagesVisual, SetAside, Stop, TableColumn, TableState, TableVisual, TablesVisual,
    TimelineEvent, TimelineVisual, Tone, Visual,
};
use reviu_core::domain::review::Side;
use reviu_core::domain::workspace::{CommitId, DiffRange, RepoPath};

fn code_ref(label: &str, path: &str, start: u32, end: u32, excerpt: &str) -> CodeRef {
    CodeRef {
        label: label.to_string(),
        path: RepoPath::new(path),
        side: Side::New,
        start,
        end,
        excerpt: excerpt.to_string(),
    }
}

fn stop(id: &str) -> Stop {
    Stop {
        id: id.to_string(),
        area: "Consulta de deudas".to_string(),
        title: "La tarjeta decía una fecha equivocada".to_string(),
        lead: "Decía una fecha y el cálculo usaba otra.".to_string(),
        ..Stop::default()
    }
}

fn valid_draft() -> GuideDraft {
    GuideDraft {
        title: "Tres fallos arreglados".to_string(),
        lead: "Dos estaban en las tarjetas que ve un lead.".to_string(),
        stops: vec![Stop {
            changes: vec![revu_core_change()],
            tests: vec![code_ref(
                "Ignora un alta anulada",
                "src/card.test.ts",
                12,
                30,
                "it('ignores a cancelled registration', () => {",
            )],
            ..stop("fecha-de-alta")
        }],
        set_aside: vec![SetAside {
            path: RepoPath::new("fixtures/page.html"),
            note: "Página de Hacienda para los tests".to_string(),
        }],
    }
}

fn revu_core_change() -> reviu_core::domain::guide::Change {
    reviu_core::domain::guide::Change {
        id: "misma-funcion".to_string(),
        title: "Pide la fecha a la función que ya calcula el ahorro".to_string(),
        body: "".to_string(),
        code: vec![code_ref(
            "La tarjeta usa currentRegistration",
            "src/card.ts",
            41,
            58,
            "const registration = currentRegistration(census)",
        )],
    }
}

fn problems(draft: &GuideDraft) -> Vec<GuideProblem> {
    draft.problems()
}

fn has_problem(draft: &GuideDraft, place_contains: &str, message_contains: &str) -> bool {
    draft.problems().iter().any(|problem| {
        problem.place.contains(place_contains) && problem.message.contains(message_contains)
    })
}

#[test]
fn parses_and_validates_the_documented_shape() {
    let json = r#"{
      "title": "Tres fallos arreglados",
      "lead": "Dos estaban en las tarjetas que ve un lead. El tercero impedía consultar sus deudas.",
      "stops": [
        {
          "id": "fecha-de-alta",
          "area": "Tarifa plana",
          "title": "La tarjeta decía una fecha equivocada",
          "lead": "Decía «empezaste el 1/2/2024». El ahorro usaba la fecha buena, 24/11/2026.",
          "before": "El texto decía que empezó el 1/2/2024.",
          "after": "Dice el 24/11/2026, igual que el cálculo del ahorro.",
          "visual": { "type": "flow", "graphs": [
            { "label": "Antes", "nodes": [
                { "id": "censo", "text": "Censo" },
                { "id": "mala", "text": "registeredIn", "detail": "1/2/2024", "tone": "before" },
                { "id": "texto", "text": "Texto de la tarjeta" } ],
              "edges": [ { "from": "censo", "to": "mala" }, { "from": "mala", "to": "texto" } ] }
          ] },
          "context": {
            "title": "La regla de la tarifa plana",
            "body": "Un autónomo nuevo paga una cuota reducida durante **12 meses completos**.\n\nUn alta que se abre y se cierra el mismo día se trata como anulada.",
            "visual": { "type": "timeline", "events": [
              { "start": "1/2/2024", "label": "Alta anulada", "note": "abierta y cerrada el mismo día", "tone": "before" },
              { "start": "24/11/2026", "end": "30/11/2027", "label": "Cuota reducida" } ] },
            "source": "LETA, art. 38 ter"
          },
          "changes": [
            { "id": "misma-funcion", "title": "Pide la fecha a la función que ya calcula el ahorro", "body": "",
              "code": [ { "label": "La tarjeta usa currentRegistration", "path": "src/card.ts", "side": "new", "start": 41, "end": 58,
                          "excerpt": "const registration = currentRegistration(census)" } ] }
          ],
          "decisions": [
            { "id": "reutilizar", "title": "Usa la función que ya existía", "body": "No añade otro cálculo de la fecha.", "reason": "Dos cálculos ya se habían separado una vez." } ],
          "questions": [
            { "id": "inicio-actividad", "title": "La reducción por inicio de actividad sigue igual", "body": "También cuenta las altas anuladas. ¿La cambio?" } ],
          "tests": [ { "label": "Ignora un alta anulada anterior", "path": "src/card.test.ts", "start": 12, "end": 30, "excerpt": "it('ignores a cancelled registration', () => {" } ],
          "more": []
        }
      ],
      "set_aside": [ { "path": "fixtures/page.html", "note": "Página de Hacienda para los tests" } ]
    }"#;
    let draft: GuideDraft = serde_json::from_str(json).unwrap();
    assert!(draft.problems().is_empty(), "{:?}", draft.problems());
    let again = serde_json::to_string(&draft).unwrap();
    assert_eq!(serde_json::from_str::<GuideDraft>(&again).unwrap(), draft);
}

#[test]
fn rejects_unknown_fields_in_the_draft_and_visuals() {
    let base = serde_json::to_value(valid_draft()).unwrap();
    let mut extra = base.clone();
    extra
        .as_object_mut()
        .unwrap()
        .insert("extra".into(), true.into());
    assert!(serde_json::from_value::<GuideDraft>(extra).is_err());

    let mut stop_extra = base.clone();
    stop_extra["stops"][0]
        .as_object_mut()
        .unwrap()
        .insert("extra".into(), true.into());
    assert!(serde_json::from_value::<GuideDraft>(stop_extra).is_err());

    let mut flow_extra: serde_json::Value = serde_json::json!({
        "type": "flow",
        "graphs": [{ "nodes": [{ "id": "a", "text": "A" }], "edges": [] }]
    });
    flow_extra["extra"] = true.into();
    assert!(serde_json::from_value::<Visual>(flow_extra).is_err());

    let mut node_extra: serde_json::Value = serde_json::json!({
        "type": "flow",
        "graphs": [{ "nodes": [{ "id": "a", "text": "A", "extra": true }], "edges": [] }]
    });
    node_extra["graphs"][0]["nodes"][0]["extra"] = true.into();
    assert!(serde_json::from_value::<Visual>(node_extra).is_err());

    assert!(serde_json::from_str::<Guide>(r#"{"schema":3,"source":{"workspace":"w","base":"a","head":"b","generated_at":"x","extra":1},"guide":{}}"#).is_err());
}

#[test]
fn validates_limits_by_characters_and_blank_text() {
    let mut draft = valid_draft();
    draft.title = "é".repeat(90);
    assert!(problems(&draft).is_empty());
    draft.title = "é".repeat(91);
    assert!(has_problem(
        &draft,
        "title",
        "title has 91 characters, the limit is 90"
    ));

    let mut draft = valid_draft();
    draft.lead = "x".repeat(281);
    assert!(has_problem(&draft, "lead", "limit is 280"));

    let mut draft = valid_draft();
    draft.stops[0].area = "x".repeat(41);
    assert!(has_problem(
        &draft,
        "stops[0]",
        "area has 41 characters, the limit is 40"
    ));

    let mut draft = valid_draft();
    draft.stops[0].title = " ".into();
    assert!(has_problem(&draft, "stops[0]", "title cannot be blank"));

    let mut draft = valid_draft();
    draft.stops[0].before = Some("x".repeat(161));
    draft.stops[0].after = Some("después".into());
    assert!(has_problem(&draft, "before", "limit is 160"));

    let mut draft = valid_draft();
    draft.stops[0].changes[0].body = "x".repeat(901);
    assert!(has_problem(&draft, "changes[0].body", "limit is 900"));

    let mut draft = valid_draft();
    draft.stops[0].before = Some("antes".into());
    assert!(has_problem(
        &draft,
        "before",
        "both be set or both be left out"
    ));
    draft.stops[0].before = None;
    draft.stops[0].after = Some("después".into());
    assert!(has_problem(
        &draft,
        "before",
        "both be set or both be left out"
    ));
    draft.stops[0].before = Some("antes".into());
    assert!(problems(&draft).is_empty());

    let mut draft = valid_draft();
    draft.set_aside[0].note = " ".into();
    assert!(has_problem(&draft, "set_aside[0].note", "cannot be blank"));
}

#[test]
fn validates_counts_per_stop_and_per_visual() {
    let mut draft = valid_draft();
    draft.stops.clear();
    assert!(has_problem(&draft, "stops", "at least 1 stop"));

    let mut draft = valid_draft();
    let one = draft.stops[0].clone();
    draft.stops = (0..13)
        .map(|index| Stop {
            id: format!("s{index}"),
            ..one.clone()
        })
        .collect();
    assert!(has_problem(&draft, "stops", "13 stops, the limit is 12"));

    let mut draft = valid_draft();
    draft.stops[0].changes = (0..5)
        .map(|index| reviu_core::domain::guide::Change {
            id: format!("c{index}"),
            ..revu_core_change()
        })
        .collect();
    assert!(has_problem(&draft, "changes", "5 changes, the limit is 4"));

    let mut draft = valid_draft();
    draft.stops[0].decisions = (0..7)
        .map(|index| reviu_core::domain::guide::Decision {
            id: format!("d{index}"),
            title: "Decisión".into(),
            body: "Cuerpo".into(),
            reason: None,
        })
        .collect();
    assert!(has_problem(
        &draft,
        "decisions",
        "7 decisions, the limit is 6"
    ));

    let mut draft = valid_draft();
    draft.stops[0].questions = (0..7)
        .map(|index| reviu_core::domain::guide::Question {
            id: format!("q{index}"),
            title: "Pregunta".into(),
            body: "Cuerpo".into(),
        })
        .collect();
    assert!(has_problem(
        &draft,
        "questions",
        "7 questions, the limit is 6"
    ));

    let event = TimelineEvent {
        start: "1/2/2024".into(),
        label: "Alta".into(),
        ..TimelineEvent::default()
    };
    let mut draft = valid_draft();
    draft.stops[0].visual = Some(Visual::Timeline(TimelineVisual {
        events: vec![event.clone()],
    }));
    assert!(has_problem(&draft, "events", "at least 2 events"));
    draft.stops[0].visual = Some(Visual::Timeline(TimelineVisual {
        events: (0..9).map(|_| event.clone()).collect(),
    }));
    assert!(has_problem(&draft, "events", "9 events, the limit is 8"));

    let mut draft = valid_draft();
    draft.stops[0].visual = Some(Visual::Flow(FlowVisual {
        graphs: (0..3).map(|_| FlowGraph::default()).collect(),
    }));
    assert!(has_problem(&draft, "graphs", "3 graphs, the limit is 2"));

    let mut draft = valid_draft();
    draft.stops[0].visual = Some(Visual::Images(ImagesVisual {
        items: (0..5)
            .map(|index| GuideImage {
                label: format!("Foto {index}"),
                file: "a.png".into(),
            })
            .collect(),
    }));
    assert!(has_problem(&draft, "items", "5 images, the limit is 4"));

    let mut draft = valid_draft();
    draft.stops[0].visual = Some(Visual::Table(TableVisual {
        columns: vec![TableColumn {
            title: "A".into(),
            tone: Tone::Plain,
        }],
        rows: vec![vec!["1".into()]],
    }));
    assert!(has_problem(&draft, "columns", "at least 2 columns"));
    draft.stops[0].visual = Some(Visual::Table(TableVisual {
        columns: (0..6).map(|_| TableColumn::default()).collect(),
        rows: vec![vec![]],
    }));
    assert!(has_problem(&draft, "columns", "6 columns, the limit is 5"));
    draft.stops[0].visual = Some(Visual::Table(TableVisual {
        columns: vec![TableColumn::default(), TableColumn::default()],
        rows: (0..13).map(|_| vec!["a".into(), "b".into()]).collect(),
    }));
    assert!(has_problem(&draft, "rows", "13 rows, the limit is 12"));
    draft.stops[0].visual = Some(Visual::Table(TableVisual {
        columns: vec![TableColumn::default(), TableColumn::default()],
        rows: vec![vec!["a".into()]],
    }));
    assert!(has_problem(&draft, "rows[0]", "1 cells"));
    draft.stops[0].visual = Some(Visual::Table(TableVisual {
        columns: vec![
            TableColumn {
                title: "Antes".into(),
                tone: Tone::Before,
            },
            TableColumn {
                title: "Ahora".into(),
                tone: Tone::After,
            },
        ],
        rows: vec![vec!["a".into(), "b".into()]],
    }));
    assert!(problems(&draft).is_empty());

    let mut draft = valid_draft();
    draft.stops[0].visual = Some(Visual::Tables(TablesVisual {
        tables: vec![DbTable {
            name: "debts".into(),
            state: TableState::Changed,
            columns: (0..17)
                .map(|index| DbColumn {
                    name: format!("c{index}"),
                    note: None,
                    state: TableState::Existing,
                })
                .collect(),
        }],
        relations: vec![],
    }));
    assert!(has_problem(
        &draft,
        "columns",
        "17 columns, the limit is 16"
    ));

    let mut draft = valid_draft();
    draft.stops[0].visual = Some(Visual::Tables(TablesVisual {
        tables: (0..7)
            .map(|index| DbTable {
                name: format!("t{index}"),
                ..DbTable::default()
            })
            .collect(),
        relations: vec![],
    }));
    assert!(has_problem(&draft, "tables", "7 tables, the limit is 6"));
}

#[test]
fn validates_ids_slug_uniqueness_and_reserved_names() {
    let mut draft = valid_draft();
    draft.stops[0].id = "Fecha_Alta".into();
    assert!(has_problem(
        &draft,
        "id",
        "lowercase letters, digits and hyphens"
    ));

    let mut draft = valid_draft();
    draft.stops[0].changes[0].id = "fecha-de-alta".into();
    assert!(has_problem(&draft, "changes[0].id", "already used"));
    draft.stops[0].changes[0].id = "otro".into();
    assert!(problems(&draft).is_empty());

    for reserved in ["overview", "files"] {
        let mut draft = valid_draft();
        draft.stops[0].id = reserved.into();
        assert!(has_problem(&draft, "id", "reserved"));
    }

    let mut draft = valid_draft();
    draft.stops[0]
        .questions
        .push(reviu_core::domain::guide::Question {
            id: " ".into(),
            title: "Pregunta".into(),
            body: "Cuerpo".into(),
        });
    assert!(has_problem(&draft, "questions", "id cannot be blank"));
}

#[test]
fn validates_flow_rules_and_layering() {
    let node = |id: &str| FlowNode {
        id: id.into(),
        text: id.into(),
        ..FlowNode::default()
    };
    let edge = |from: &str, to: &str| FlowEdge {
        from: from.into(),
        to: to.into(),
        ..FlowEdge::default()
    };
    let graph = |nodes: Vec<FlowNode>, edges: Vec<FlowEdge>| FlowGraph {
        label: None,
        nodes,
        edges,
    };
    let mut draft = valid_draft();
    draft.stops[0].visual = Some(Visual::Flow(FlowVisual {
        graphs: vec![graph(
            vec![node("a"), node("b")],
            vec![edge("a", "missing")],
        )],
    }));
    assert!(has_problem(&draft, "edges[0].to", "unknown node"));

    draft.stops[0].visual = Some(Visual::Flow(FlowVisual {
        graphs: vec![graph(vec![node("a")], vec![edge("a", "a")])],
    }));
    assert!(has_problem(&draft, "edges[0]", "itself"));

    draft.stops[0].visual = Some(Visual::Flow(FlowVisual {
        graphs: vec![graph(
            vec![node("a"), node("b")],
            vec![edge("a", "b"), edge("b", "a")],
        )],
    }));
    assert!(has_problem(&draft, "edges", "cycle"));

    draft.stops[0].visual = Some(Visual::Flow(FlowVisual {
        graphs: vec![graph(
            (0..13).map(|index| node(&format!("n{index}"))).collect(),
            vec![],
        )],
    }));
    assert!(has_problem(&draft, "nodes", "13 nodes, the limit is 12"));

    draft.stops[0].visual = Some(Visual::Flow(FlowVisual {
        graphs: vec![graph(
            (0..6).map(|index| node(&format!("n{index}"))).collect(),
            (1..6)
                .map(|index| edge(&format!("n{}", index - 1), &format!("n{index}")))
                .collect(),
        )],
    }));
    assert!(has_problem(&draft, "edges", "6 layers, the limit is 5"));

    draft.stops[0].visual = Some(Visual::Flow(FlowVisual {
        graphs: vec![graph(
            (0..5).map(|index| node(&format!("n{index}"))).collect(),
            vec![],
        )],
    }));
    assert!(has_problem(
        &draft,
        "nodes",
        "layer 0 has 5 nodes, the limit is 4"
    ));

    draft.stops[0].visual = Some(Visual::Flow(FlowVisual {
        graphs: vec![graph(
            vec![node("left"), node("top"), node("bottom"), node("right")],
            vec![
                edge("left", "top"),
                edge("left", "bottom"),
                edge("top", "right"),
                edge("bottom", "right"),
            ],
        )],
    }));
    assert!(problems(&draft).is_empty());
}

#[test]
fn flow_layers_use_the_longest_path_and_author_order() {
    let graph = FlowGraph {
        label: None,
        nodes: ["a", "b", "c", "d", "e"]
            .into_iter()
            .map(|id| FlowNode {
                id: id.into(),
                text: id.into(),
                ..FlowNode::default()
            })
            .collect(),
        edges: [("a", "b"), ("a", "c"), ("b", "d"), ("c", "e"), ("d", "e")]
            .into_iter()
            .map(|(from, to)| FlowEdge {
                from: from.into(),
                to: to.into(),
                ..FlowEdge::default()
            })
            .collect(),
    };
    assert_eq!(
        graph.layers(),
        Some(vec![vec![0], vec![1, 2], vec![3], vec![4]])
    );
    let mut cyclic = graph.clone();
    cyclic.edges.push(FlowEdge {
        from: "e".into(),
        to: "a".into(),
        ..FlowEdge::default()
    });
    assert_eq!(cyclic.layers(), None);
    let mut unknown = graph.clone();
    unknown.edges.push(FlowEdge {
        from: "a".into(),
        to: "zzz".into(),
        ..FlowEdge::default()
    });
    assert_eq!(unknown.layers(), None);
    let ordered = FlowGraph {
        label: None,
        nodes: vec![
            FlowNode {
                id: "z".into(),
                text: "Z".into(),
                ..FlowNode::default()
            },
            FlowNode {
                id: "a".into(),
                text: "A".into(),
                ..FlowNode::default()
            },
        ],
        edges: vec![],
    };
    assert_eq!(ordered.layers(), Some(vec![vec![0, 1]]));
}

#[test]
fn validates_relations_against_real_tables_and_columns() {
    let table = |name: &str, column: &str| DbTable {
        name: name.into(),
        state: TableState::Existing,
        columns: vec![DbColumn {
            name: column.into(),
            note: None,
            state: TableState::Existing,
        }],
    };
    let relation = DbRelation {
        from_table: "debts".into(),
        from_column: "user_id".into(),
        to_table: "users".into(),
        label: None,
    };
    let mut draft = valid_draft();
    draft.stops[0].visual = Some(Visual::Tables(TablesVisual {
        tables: vec![table("debts", "user_id"), table("users", "id")],
        relations: vec![relation.clone()],
    }));
    assert!(problems(&draft).is_empty());

    draft.stops[0].visual = Some(Visual::Tables(TablesVisual {
        tables: vec![table("debts", "other")],
        relations: vec![relation.clone()],
    }));
    assert!(has_problem(
        &draft,
        "relations[0].from_column",
        "not in this visual"
    ));

    draft.stops[0].visual = Some(Visual::Tables(TablesVisual {
        tables: vec![table("debts", "user_id")],
        relations: vec![relation.clone()],
    }));
    assert!(has_problem(&draft, "relations[0].to_table", "users"));

    draft.stops[0].visual = Some(Visual::Tables(TablesVisual {
        tables: vec![table("debts", "user_id")],
        relations: vec![DbRelation {
            from_table: "missing".into(),
            ..relation
        }],
    }));
    assert!(has_problem(&draft, "relations[0].from_table", "missing"));
}

#[test]
fn validates_images_and_code_refs() {
    let mut draft = valid_draft();
    draft.stops[0].visual = Some(Visual::Images(ImagesVisual {
        items: vec![GuideImage {
            label: "Tarjeta".into(),
            file: "shots/card.PNG".into(),
        }],
    }));
    assert!(problems(&draft).is_empty());
    draft.stops[0].visual = Some(Visual::Images(ImagesVisual {
        items: vec![GuideImage {
            label: "Tarjeta".into(),
            file: "shots/card.bmp".into(),
        }],
    }));
    assert!(has_problem(&draft, "items[0].file", "png, jpg or gif"));

    let mut draft = valid_draft();
    draft.stops[0].changes[0].code[0].start = 0;
    assert!(has_problem(&draft, "code[0].start", "at least 1"));
    draft.stops[0].changes[0].code[0].start = 10;
    draft.stops[0].changes[0].code[0].end = 9;
    assert!(has_problem(
        &draft,
        "code[0].start",
        "must not be after end"
    ));
    draft.stops[0].changes[0].code[0].start = 1;
    draft.stops[0].changes[0].code[0].end = CODE_REF_LINE_LIMIT + 1;
    assert!(has_problem(&draft, "code[0].end", "121 lines"));
    draft.stops[0].changes[0].code[0].end = CODE_REF_LINE_LIMIT;
    assert!(problems(&draft).is_empty());

    let mut draft = valid_draft();
    draft.stops[0].tests[0].excerpt = " ".into();
    assert!(has_problem(&draft, "tests[0].excerpt", "cannot be blank"));
}

#[test]
fn code_ref_locate_returns_the_exact_line_and_explains_failures() {
    let source = "fn first() {}\n    const value = currentRegistration(census);\nlast();\n";
    let reference = code_ref(
        "La tarjeta",
        "src/card.ts",
        2,
        3,
        "  const value = currentRegistration(census);  ",
    );
    assert_eq!(
        reference.locate(source).unwrap(),
        "    const value = currentRegistration(census);"
    );

    let mut wrong = reference.clone();
    wrong.excerpt = "other".into();
    let error = wrong.locate(source).unwrap_err();
    assert!(matches!(
        error,
        CodeRefProblem::ExcerptMismatch { line: 2, .. }
    ));
    assert!(
        error
            .to_string()
            .contains("const value = currentRegistration(census);")
    );
    assert!(error.to_string().contains("other"));

    let mut past = reference.clone();
    past.end = 10;
    let error = past.locate(source).unwrap_err();
    assert!(matches!(
        error,
        CodeRefProblem::PastEnd { end: 10, lines: 3 }
    ));
    assert!(error.to_string().contains("past the end"));
    assert!(error.to_string().contains("3 lines"));
}

#[test]
fn guide_staleness_compares_both_range_endpoints() {
    let guide = Guide {
        schema: GUIDE_SCHEMA,
        source: GuideSource {
            workspace: "w".into(),
            base: CommitId::new("base"),
            head: CommitId::new("head"),
            thread_id: None,
            generated_at: "2026-12-15T20:10:00Z".into(),
        },
        guide: valid_draft(),
    };
    let current = DiffRange {
        base: CommitId::new("base"),
        head: CommitId::new("head"),
    };
    assert!(!guide.is_stale_for(&current));
    assert!(guide.is_stale_for(&DiffRange {
        base: CommitId::new("other"),
        head: CommitId::new("head"),
    }));
    assert!(guide.is_stale_for(&DiffRange {
        base: CommitId::new("base"),
        head: CommitId::new("other"),
    }));
}
