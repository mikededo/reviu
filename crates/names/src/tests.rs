use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use reviu_core::domain::names::{
    Certainty, MAX_NAME_SITES, NameAsk, NameEnd, NameEvent, NameHeading, NameQuery, NameSite,
};
use reviu_core::domain::review::Side;
use reviu_core::domain::workspace::RepoPath;
use reviu_core::ports::{ContentId, PortError, SourceFile, SourceReader, SourceTree};

use crate::{Names, Versions};

struct Memory {
    files: Vec<SourceFile>,
    contents: Vec<Vec<u8>>,
    cancel_on_read: Option<Arc<AtomicBool>>,
}

impl Memory {
    fn new<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut files: Vec<_> = files
            .into_iter()
            .map(|(path, source)| {
                let mut hasher = DefaultHasher::new();
                source.hash(&mut hasher);
                let content = Some(ContentId(hasher.finish().into()));
                (
                    SourceFile {
                        path: RepoPath::new(path),
                        content,
                    },
                    source.as_bytes().to_vec(),
                )
            })
            .collect();
        files.sort_by(|(a, _), (b, _)| a.path.cmp(&b.path));
        let (files, contents) = files.into_iter().unzip();
        Self {
            files,
            contents,
            cancel_on_read: None,
        }
    }
}

struct MemoryReader<'a>(&'a Memory);

impl SourceTree for Memory {
    fn files(&self) -> &[SourceFile] {
        &self.files
    }
    fn reader(&self) -> Result<Box<dyn SourceReader + '_>, PortError> {
        Ok(Box::new(MemoryReader(self)))
    }
}

impl SourceReader for MemoryReader<'_> {
    fn read(&mut self, index: usize) -> Result<Option<&[u8]>, PortError> {
        if let Some(stop) = &self.0.cancel_on_read {
            stop.store(true, Relaxed);
        }
        Ok(Some(self.0.contents[index].as_slice()))
    }
}

struct Answer {
    heading: NameHeading,
    sites: Vec<NameSite>,
    end: NameEnd,
}

impl Answer {
    fn points(&self) -> Vec<(&str, u32, bool)> {
        self.sites
            .iter()
            .map(|site| (site.path.as_str(), site.line, site.defines))
            .collect()
    }
}

fn find(names: &Names, query: &NameQuery, versions: Versions<'_>) -> Answer {
    let mut events = Vec::new();
    let end = names
        .find(query, &versions, &AtomicBool::new(false), &mut |event| {
            events.push(event)
        })
        .unwrap();
    let mut events = events.into_iter();
    let Some(NameEvent::Heading(heading)) = events.next() else {
        panic!("first event must be a heading");
    };
    let mut sites = Vec::new();
    for event in events {
        let NameEvent::Sites(mut batch) = event else {
            panic!("heading sent twice");
        };
        assert!(!batch.is_empty());
        sites.append(&mut batch);
    }
    Answer {
        heading,
        sites,
        end,
    }
}

fn query(path: &str, name: &str, ask: NameAsk, line: u32, column: u32) -> NameQuery {
    NameQuery {
        name: name.into(),
        ask,
        side: Side::New,
        path: RepoPath::new(path),
        line,
        column,
    }
}

fn in_memory(files: &[(&str, &str)], query: &NameQuery) -> Answer {
    find(
        &Names::default(),
        query,
        Versions {
            new: Arc::new(Memory::new(files.iter().copied())),
            old: &|| Ok(Arc::new(Memory::new([]))),
            changed: &[],
        },
    )
}

fn at(path: &str, source: &str, name: &str, line: u32, occurrence: usize) -> NameQuery {
    let (column, _) = source
        .lines()
        .nth(line as usize - 1)
        .unwrap()
        .match_indices(name)
        .nth(occurrence)
        .unwrap();
    query(path, name, NameAsk::Definition, line, column as u32)
}

#[test]
fn rust_imports_may_supply_a_constant_pattern() {
    for import in ["use m::chip;", "use m::*;", "use m::{chip};"] {
        let source = format!(
            "mod m;\n{import}\nfn f(value: u8) -> u8 {{ match value {{ chip => chip, _ => 0 }} }}"
        );
        for occurrence in [0, 1] {
            let answer = in_memory(
                &[("main.rs", &source), ("m.rs", "pub const chip: u8 = 1;")],
                &at("main.rs", &source, "chip", 3, occurrence),
            );
            assert_eq!(answer.heading.ask, NameAsk::Definition, "{import}");
            assert_eq!(answer.heading.certainty, Certainty::ByName, "{import}");
            assert_eq!(answer.points(), [("m.rs", 1, true)], "{import}");
        }
    }
}

#[test]
fn svelte_named_import_ignores_instance_props() {
    let source = "import { chip } from './Widget.svelte';\nchip;";
    for module in ["module", "context = 'module'"] {
        let component = format!(
            "<script {module}>export * from './values';</script>\n<script>export let chip = 2;</script>"
        );
        let answer = in_memory(
            &[
                ("main.ts", source),
                ("Widget.svelte", &component),
                ("values.ts", "export const chip = 1;"),
            ],
            &at("main.ts", source, "chip", 2, 0),
        );
        assert_eq!(answer.heading.certainty, Certainty::Exact, "{module}");
        assert_eq!(answer.points(), [("values.ts", 1, true)], "{module}");
    }
}

#[test]
fn swift_bindings_are_visible_in_subsequent_initializers_in_the_same_declaration() {
    let path = "main.swift";
    let source =
        "func run(_ chip: Int) {\n let chip = chip + 1, other = chip\n print(chip, other)\n}";
    for (line, occurrence, definition) in [(2, 1, 1), (2, 2, 2), (3, 0, 2)] {
        let answer = in_memory(
            &[(path, source)],
            &at(path, source, "chip", line, occurrence),
        );
        assert_eq!(answer.heading.certainty, Certainty::Exact);
        assert_eq!(
            answer.points(),
            [(path, definition, true)],
            "line {line} hit {occurrence}"
        );
    }
}

#[test]
fn typescript_enum_initializers_do_not_prove_a_lexical_binding() {
    let path = "main.ts";
    let source = "const chip = 1;\nenum E { chip = 2, other = chip }\nchip;";
    let answer = in_memory(&[(path, source)], &at(path, source, "chip", 2, 1));
    assert_eq!(answer.heading.certainty, Certainty::ByName);
    assert_eq!(answer.points(), [(path, 1, true), (path, 2, true)]);
    let split = "const chip = 1;\nenum E { chip = 2 }\nenum E { other = chip }";
    let answer = in_memory(&[(path, split)], &at(path, split, "chip", 3, 0));
    assert_eq!(answer.heading.certainty, Certainty::ByName);
    let outside = in_memory(&[(path, source)], &at(path, source, "chip", 3, 0));
    assert_eq!(outside.heading.certainty, Certainty::Exact);
    assert_eq!(outside.points(), [(path, 1, true)]);
}

#[test]
fn javascript_with_bodies_do_not_prove_a_lexical_binding() {
    let path = "main.js";
    let source = "function f(chip) {\n with (obj) { consume(chip); }\n consume(chip);\n}";
    let answer = in_memory(&[(path, source)], &at(path, source, "chip", 2, 0));
    assert_eq!(answer.heading.certainty, Certainty::ByName);
    let uses = in_memory(&[(path, source)], &at(path, source, "chip", 1, 0));
    assert_eq!(uses.heading.ask, NameAsk::Uses);
    assert_eq!(uses.heading.certainty, Certainty::ByName);
    let outside = in_memory(&[(path, source)], &at(path, source, "chip", 3, 0));
    assert_eq!(outside.heading.certainty, Certainty::Exact);
    assert_eq!(outside.points(), [(path, 1, true)]);
}

struct Stalled {
    memory: Memory,
    release: std::sync::Barrier,
    later_read: std::sync::mpsc::Sender<()>,
}

struct StalledReader<'a>(&'a Stalled);

impl SourceTree for Stalled {
    fn files(&self) -> &[SourceFile] {
        self.memory.files()
    }
    fn reader(&self) -> Result<Box<dyn SourceReader + '_>, PortError> {
        Ok(Box::new(StalledReader(self)))
    }
}

impl SourceReader for StalledReader<'_> {
    fn read(&mut self, index: usize) -> Result<Option<&[u8]>, PortError> {
        if index == 0 {
            self.0.release.wait();
        }
        if index == self.0.memory.files.len() - 1 {
            let _ = self.0.later_read.send(());
        }
        Ok(Some(self.0.memory.contents[index].as_slice()))
    }
}

#[test]
fn stalled_prefix_does_not_materialize_queued_sites() {
    if std::thread::available_parallelism().map_or(1, usize::from) < 2 {
        return;
    }
    let source = "chip;\n".repeat(1_000);
    let names = Names::default();
    let warm = Memory::new([("cached.ts", source.as_str())]);
    let stop = AtomicBool::new(false);
    let cached = crate::search::Search {
        names: &names,
        stop: &stop,
    }
    .inspect(
        &warm,
        0,
        &crate::search::Needle::new("chip"),
        crate::search::ReadFor::Uses,
    )
    .unwrap()
    .unwrap();
    let sample = &cached.hits[0].text;
    let before = Arc::strong_count(sample);
    let (later_read, reached_later_read) = std::sync::mpsc::channel();
    let paths = (0..24)
        .map(|i| format!("dense{i:02}.ts"))
        .collect::<Vec<_>>();
    let files = [("a.ts", "chip;"), ("z.ts", "holder.chip;")]
        .into_iter()
        .chain(paths.iter().map(|path| (path.as_str(), source.as_str())));
    let tree = Arc::new(Stalled {
        memory: Memory::new(files),
        release: std::sync::Barrier::new(2),
        later_read,
    });
    std::thread::scope(|scope| {
        let scan_tree = tree.clone();
        let run = scope.spawn(|| {
            find(
                &names,
                &query("unlisted.ts", "chip", NameAsk::Uses, 99, 0),
                Versions {
                    new: scan_tree,
                    old: &|| panic!("new uses start at once"),
                    changed: &[],
                },
            )
        });
        reached_later_read.recv().unwrap();
        let queued = Arc::strong_count(sample);
        tree.release.wait();
        let answer = run.join().unwrap();
        assert_eq!(
            queued, before,
            "sites allocated while rank zero was blocked"
        );
        assert_eq!(answer.end, NameEnd::Capped);
        assert_eq!(answer.sites.len(), MAX_NAME_SITES);
        assert_eq!(answer.sites[0].path.as_str(), "a.ts");
    });
}

#[test]
fn unmodelled_declarations_do_not_prove_a_lexical_binding() {
    for (path, source, line, occurrence) in [
        (
            "main.ts",
            "const chip = 1;\nnamespace E { export const chip = 2; }\nnamespace E { export const x = chip; }",
            3,
            0,
        ),
        (
            "main.swift",
            "func run(_ chip: Int) {\n let other = { [chip = 2] in chip }\n}",
            2,
            1,
        ),
        (
            "main.swift",
            "func run(_ chip: Int) {\n switch value {\n case let .a(chip), let .b(chip): print(chip)\n default: break\n }\n}",
            3,
            2,
        ),
        (
            "main.rs",
            "const chip: u8 = 1;\nfn f() { make_const!(); chip; }",
            2,
            0,
        ),
    ] {
        let answer = in_memory(
            &[(path, source)],
            &at(path, source, "chip", line, occurrence),
        );
        assert_eq!(answer.heading.certainty, Certainty::ByName, "{source}");
    }
}

#[test]
fn typescript_infer_can_shadow_an_outer_type() {
    let path = "main.ts";
    let source = "type chip = string;\ntype Wrap<T> = T extends infer chip ? chip : never;";
    let answer = in_memory(&[(path, source)], &at(path, source, "chip", 2, 1));
    assert_eq!(answer.heading.certainty, Certainty::ByName);
}

#[test]
fn typescript_merged_exports_take_precedence_over_star_reexports() {
    let source = "import { chip } from './index';\nchip();";
    let answer = in_memory(
        &[
            ("main.ts", source),
            (
                "index.ts",
                "export function chip() {}\nexport namespace chip { export const x = 1; }\nexport * from './other';",
            ),
            ("other.ts", "export function chip() {}"),
        ],
        &at("main.ts", source, "chip", 2, 0),
    );
    assert_eq!(answer.heading.certainty, Certainty::ByName);
}

#[test]
fn swift_nested_types_cannot_capture_outer_locals() {
    let path = "main.swift";
    let source = "func run(_ chip: Int) {\n struct Nested {\n let chip = 2\n func f() { print(chip) }\n }\n}";
    let answer = in_memory(&[(path, source)], &at(path, source, "chip", 4, 0));
    assert_eq!(answer.heading.certainty, Certainty::ByName);
}

#[test]
fn luau_multiple_assignment_evaluates_initializers_before_binding() {
    let path = "main.luau";
    let source = "local chip = 1\ndo\n local chip, other = 2, chip\n chip, other = other, chip\n print(chip)\nend";
    for (line, occurrence, definition) in [(3, 1, 1), (4, 0, 3), (4, 1, 3), (5, 0, 3)] {
        let answer = in_memory(
            &[(path, source)],
            &at(path, source, "chip", line, occurrence),
        );
        assert_eq!(answer.heading.certainty, Certainty::Exact);
        assert_eq!(
            answer.points(),
            [(path, definition, true)],
            "line {line} hit {occurrence}"
        );
    }
}

#[test]
fn default_parameter_is_outside_body_var_scope() {
    let path = "main.ts";
    let source = "const chip = 1;\nfunction f(x = chip) {\n  var chip = 2;\n  return chip;\n}";
    for (use_line, definition) in [(2, 1), (4, 3)] {
        let answer = in_memory(&[(path, source)], &at(path, source, "chip", use_line, 0));
        assert_eq!(answer.heading.certainty, Certainty::Exact);
        assert_eq!(answer.points(), [(path, definition, true)]);
    }
}

#[test]
fn swift_guard_binding_is_visible_after_the_guard_not_in_its_initializer() {
    let path = "main.swift";
    let source =
        "func run(_ chip: Int?) {\n  guard let chip = chip else { return }\n  print(chip)\n}";
    for (use_line, occurrence, definition) in [(2, 1, 1), (3, 0, 2)] {
        let answer = in_memory(
            &[(path, source)],
            &at(path, source, "chip", use_line, occurrence),
        );
        assert_eq!(answer.heading.certainty, Certainty::Exact);
        assert_eq!(answer.points(), [(path, definition, true)]);
    }
}

#[test]
fn rust_bare_constant_patterns_are_references_not_bindings() {
    let path = "main.rs";
    let source = "fn run(value: usize) {\n  match value { CHIP => consume(CHIP), _ => () };\n}\nconst CHIP: usize = 1;";
    let answer = in_memory(&[(path, source)], &at(path, source, "CHIP", 2, 0));
    assert_eq!(answer.heading.ask, NameAsk::Definition);
    assert_eq!(answer.heading.certainty, Certainty::Exact);
    assert_eq!(answer.points(), [(path, 4, true)]);
}

#[test]
fn dense_long_line_reuses_windows_and_keeps_real_ranges() {
    let source = format!("export const chip = 1;\n{}", "chip;".repeat(60_000));
    let answer = in_memory(
        &[("a.ts", &source)],
        &query("a.ts", "chip", NameAsk::Uses, 2, 0),
    );
    assert_eq!(answer.end, NameEnd::Capped);
    assert_eq!(answer.sites.len(), MAX_NAME_SITES);
    let windows = answer
        .sites
        .iter()
        .filter(|site| site.line == 2)
        .map(|site| {
            assert_eq!(
                &site.text[site.name.start as usize..site.name.end as usize],
                "chip"
            );
            site.text.as_ptr()
        })
        .collect::<std::collections::HashSet<_>>();
    assert!(
        windows.len() < 300,
        "{} separate snippet allocations",
        windows.len()
    );
}

#[test]
fn old_exact_import_beats_an_unrelated_new_declaration() {
    let a = "import { chip } from './b';\nchip;";
    let mut sought = at("a.ts", a, "chip", 2, 0);
    sought.side = Side::Old;
    let answer = find(
        &Names::default(),
        &sought,
        Versions {
            new: Arc::new(Memory::new([
                ("a.ts", a),
                ("b.ts", "export {}"),
                ("c.ts", "export const chip = 2;"),
            ])),
            old: &|| {
                Ok(Arc::new(Memory::new([
                    ("a.ts", a),
                    ("b.ts", "export const chip = 1;"),
                ])))
            },
            changed: &[],
        },
    );
    assert_eq!(answer.heading.side, Side::Old);
    assert_eq!(answer.heading.certainty, Certainty::Exact);
    assert_eq!(answer.points(), [("b.ts", 1, true)]);
}

#[test]
fn unicode_spaces_split_words_but_combining_marks_do_not() {
    let path = "a.ts";
    let source =
        "export const\u{a0}chip = 1;\nexport const chip\u{301} = 2;\nexport const échip = 3;";
    let answer = in_memory(
        &[(path, source)],
        &query(path, "chip", NameAsk::Definition, 99, 0),
    );
    assert_eq!(answer.points(), [(path, 1, true)]);
}

#[test]
fn svelte_store_uses_show_both_written_spellings_without_counting_runes() {
    let path = "a.svelte";
    let source = "<script>\n import { writable } from 'svelte/store';\n const chip = writable(1);\n const state = 0;\n $state();\n</script>\n{$chip} {chip}";
    let found = in_memory(&[(path, source)], &at(path, source, "$chip", 7, 0));
    assert_eq!(found.heading.certainty, Certainty::Exact);
    assert_eq!(found.points(), [(path, 3, true)]);
    let uses = in_memory(
        &[(path, source)],
        &NameQuery {
            ask: NameAsk::Uses,
            ..at(path, source, "$chip", 7, 0)
        },
    );
    assert_eq!(uses.heading.certainty, Certainty::Exact);
    assert_eq!(
        uses.points(),
        [(path, 3, true), (path, 7, false), (path, 7, false)]
    );
    assert_eq!(
        uses.sites
            .iter()
            .map(|site| &site.text[site.name.start as usize..site.name.end as usize])
            .collect::<Vec<_>>(),
        ["chip", "$chip", "chip"]
    );
    let rune = in_memory(&[(path, source)], &at(path, source, "$state", 5, 0));
    assert!(rune.sites.is_empty());
}

#[test]
fn call_arguments_do_not_declare_member_keys_except_object_freeze() {
    let path = "a.ts";
    let source = "const settings = send({ chip: 1 });\nconst constants = Object.freeze({ chip: 2 });\nconst task = send({ chip: () => 3 });";
    let answer = in_memory(
        &[(path, source)],
        &query(path, "chip", NameAsk::Definition, 99, 0),
    );
    assert_eq!(answer.points(), [(path, 2, true)]);
}

#[test]
fn web_scopes_keep_hoisting_and_lexical_shadowing_distinct() {
    let path = "main.ts";
    for (source, uses) in [
        (
            "function f() {\n consume(chip);\n { var chip = 1; }\n}",
            vec![(2, 0, 3)],
        ),
        (
            "function f() {\n chip();\n function chip() {}\n}",
            vec![(2, 0, 3)],
        ),
        (
            "const chip = 0;\n{\n consume(chip);\n let chip = 1;\n}",
            vec![(3, 0, 4)],
        ),
        (
            "const chip = 0;\nconst f = function chip(x = chip) {\n return chip;\n};",
            vec![(2, 1, 2), (3, 0, 2)],
        ),
        (
            "const chip = 0;\nconst C = class chip {\n static get result() { return chip; }\n};",
            vec![(3, 0, 2)],
        ),
        (
            "const chip = 0;\ntry {} catch (chip) {\n consume(chip);\n}\nconsume(chip);",
            vec![(3, 0, 2), (5, 0, 1)],
        ),
        (
            "const chip = 0;\nfor (let chip = 1; chip < 2; chip++) {\n consume(chip);\n}\nconsume(chip);",
            vec![(2, 1, 2), (3, 0, 2), (5, 0, 1)],
        ),
    ] {
        for (line, occurrence, definition) in uses {
            let answer = in_memory(
                &[(path, source)],
                &at(path, source, "chip", line, occurrence),
            );
            assert_eq!(
                answer.heading.certainty,
                Certainty::Exact,
                "{source}:{line}"
            );
            assert_eq!(
                answer.points(),
                [(path, definition, true)],
                "{source}:{line}"
            );
        }
    }
}

#[test]
fn web_parameter_var_redeclarations_do_not_point_to_an_arbitrary_declaration() {
    let path = "main.ts";
    let source = "function f(chip: number) {\n  var chip;\n  return chip;\n}";
    let answer = in_memory(&[(path, source)], &at(path, source, "chip", 3, 0));
    assert_eq!(answer.heading.certainty, Certainty::ByName);
    assert_eq!(answer.points(), [(path, 1, true), (path, 2, true)]);
}

#[test]
fn swift_condition_bindings_exclude_initializers_and_else_branches() {
    let path = "main.swift";
    let source = "func f(_ chip: Int?) {\n if let chip = chip, chip != 0 { print(chip) } else { print(chip) }\n while let chip = chip, chip != 0 { print(chip) }\n guard let chip else { print(chip); return }\n print(chip)\n}";
    for (line, occurrence, declaration) in [
        (2, 1, 1),
        (2, 2, 2),
        (2, 3, 2),
        (2, 4, 1),
        (3, 1, 1),
        (3, 2, 3),
        (3, 3, 3),
        (4, 1, 1),
        (5, 0, 4),
    ] {
        let answer = in_memory(
            &[(path, source)],
            &at(path, source, "chip", line, occurrence),
        );
        assert_eq!(
            answer.heading.certainty,
            Certainty::Exact,
            "line {line} hit {occurrence}"
        );
        assert_eq!(
            answer.points(),
            [(path, declaration, true)],
            "line {line} hit {occurrence}"
        );
    }
}

#[test]
fn swift_case_bindings_cover_where_and_case_body() {
    let path = "main.swift";
    let source = "func f(_ chip: Int?) {\n if case let .some(chip) = chip { print(chip) }\n switch chip {\n case let .some(chip) where chip > 0:\n   print(chip)\n default: break\n }\n}";
    for (line, occurrence, declaration) in [(2, 1, 1), (2, 2, 2), (4, 1, 4), (5, 0, 4)] {
        let answer = in_memory(
            &[(path, source)],
            &at(path, source, "chip", line, occurrence),
        );
        assert_eq!(
            answer.heading.certainty,
            Certainty::Exact,
            "line {line} hit {occurrence}"
        );
        assert_eq!(
            answer.points(),
            [(path, declaration, true)],
            "line {line} hit {occurrence}"
        );
    }
}

#[test]
fn luau_repeat_conditions_share_the_body_scope_and_local_functions_recurse() {
    let path = "main.luau";
    let source = "local chip = 0\nrepeat\n local chip = chip + 1\nuntil chip > 0\nlocal function chip()\n return chip()\nend";
    for (line, occurrence, declaration) in [(3, 1, 1), (4, 0, 3), (6, 0, 5)] {
        let answer = in_memory(
            &[(path, source)],
            &at(path, source, "chip", line, occurrence),
        );
        assert_eq!(answer.heading.certainty, Certainty::Exact);
        assert_eq!(answer.points(), [(path, declaration, true)], "line {line}");
    }
}

#[test]
fn rust_closures_capture_bindings_but_nested_functions_do_not() {
    let path = "main.rs";
    let source = "fn chip() {}\nfn outer() {\n let chip = 1;\n let closure = || { let chip = chip + 1; consume(chip); };\n fn inner() { consume(chip); }\n}";
    for (line, occurrence, declaration) in [(4, 1, 3), (4, 2, 4), (5, 0, 1)] {
        let answer = in_memory(
            &[(path, source)],
            &at(path, source, "chip", line, occurrence),
        );
        assert_eq!(answer.heading.certainty, Certainty::Exact);
        assert_eq!(
            answer.points(),
            [(path, declaration, true)],
            "line {line} hit {occurrence}"
        );
    }
}

#[test]
fn rust_lowercase_items_leave_patterns_unproven() {
    let path = "main.rs";
    let source = "struct chip;\nfn run(chip: chip, other: Option<chip>) {\n if let Some(chip) = other { consume(chip); }\n let chip = chip;\n}";
    for (line, occurrence) in [(2, 0), (3, 0), (4, 0)] {
        let answer = in_memory(
            &[(path, source)],
            &at(path, source, "chip", line, occurrence),
        );
        assert_eq!(answer.heading.ask, NameAsk::Definition);
        assert_eq!(answer.heading.certainty, Certainty::ByName);
        assert_eq!(answer.points(), [(path, 1, true)]);
    }
}

#[test]
fn rust_let_chains_scope_the_binding_over_following_conditions() {
    let path = "main.rs";
    let source = "fn run(chip: Option<i32>) {\n if let Some(chip) = chip && chip > 0 {\n  consume(chip);\n }\n}";
    for (line, occurrence, declaration) in [(2, 1, 1), (2, 2, 2), (3, 0, 2)] {
        let answer = in_memory(
            &[(path, source)],
            &at(path, source, "chip", line, occurrence),
        );
        assert_eq!(answer.heading.certainty, Certainty::Exact);
        assert_eq!(
            answer.points(),
            [(path, declaration, true)],
            "line {line} hit {occurrence}"
        );
    }
}

#[test]
fn rust_macro_tokens_labels_and_lifetimes_are_not_exact_value_references() {
    let path = "main.rs";
    let source = "const chip: usize = 1;\nfn f<'chip>() {\n emit_tokens!(chip);\n 'chip: loop { break 'chip; }\n}";
    for (line, occurrence) in [(2, 0), (3, 0), (4, 0), (4, 1)] {
        let answer = in_memory(
            &[(path, source)],
            &at(path, source, "chip", line, occurrence),
        );
        assert_eq!(
            answer.heading.certainty,
            Certainty::ByName,
            "line {line} hit {occurrence}"
        );
    }
}

#[test]
fn svelte_store_syntax_without_a_component_declaration_remains_by_name() {
    let path = "a.svelte";
    let source = "<script>import { chip } from './store';</script>\n{$chip}";
    let answer = in_memory(
        &[
            (path, source),
            ("store.ts", "export const chip = writable(1);"),
        ],
        &at(path, source, "$chip", 2, 0),
    );
    assert_eq!(answer.heading.certainty, Certainty::ByName);
    assert_eq!(answer.points(), [("store.ts", 1, true)]);
}

#[test]
fn finds_language_sites_but_not_comments_strings_or_markup_text() {
    let fixtures = [
        (
            "demo.ts",
            "export const chip = 1;\nchip;\n// chip\n'chip';\n`chip ${chip}`;",
            vec![1, 2, 5],
        ),
        (
            "demo.tsx",
            "export const chip = 1;\nconst x = <div>chip{chip}</div>;\n// chip\n'chip';",
            vec![1, 2],
        ),
        (
            "demo.jsx",
            "export const chip = 1;\nconst x = <div>chip{chip}</div>;\n// chip\n'chip';\n`chip ${chip}`;",
            vec![1, 2, 5],
        ),
        (
            "demo.svelte",
            "<script>export let chip = 1;</script>\n<span class:chip>{chip} chip</span>\n<!-- chip -->\n<div title=\"chip\"/>\n<style>.chip {color:red}</style>",
            vec![1, 2, 2],
        ),
        (
            "demo.rs",
            "fn chip() {}\nfn main() { chip(); }\n// chip\nconst S: &str = \"chip\";",
            vec![1, 2],
        ),
        (
            "demo.swift",
            "func chip() {}\nchip()\n// chip\nlet a = \"chip\"\nlet b = \"chip \\(chip())\"",
            vec![1, 2, 5],
        ),
        (
            "demo.luau",
            "local function chip() end\nchip()\n-- chip\nlocal a = 'chip'\nlocal b = `chip {chip()}`",
            vec![1, 2, 5],
        ),
    ];
    for (path, source, lines) in fixtures {
        let sought = query(path, "chip", NameAsk::Uses, 99, 0);
        let answer = in_memory(&[(path, source)], &sought);
        assert_eq!(answer.heading.certainty, Certainty::ByName, "{path}");
        assert_eq!(
            answer.points(),
            lines
                .into_iter()
                .map(|line| (path, line, line == 1))
                .collect::<Vec<_>>(),
            "{path}"
        );
        let definition = in_memory(
            &[(path, source)],
            &NameQuery {
                ask: NameAsk::Definition,
                ..sought
            },
        );
        assert_eq!(definition.points(), [(path, 1, true)], "{path}");
    }
}

#[test]
fn marks_member_and_destructured_definitions_across_line_breaks() {
    let fixtures = [
        (
            "demo.ts",
            "const {\n source: chip\n} = input;\nconst obj = { chip() {} };\nclass C {\n  chip!: string;\n}\nenum E { chip }",
            vec![2, 4, 6, 8],
        ),
        (
            "demo.rs",
            "struct Obj { chip: i32 }\ntrait T { fn chip(&self); }\nimpl T for Obj { fn chip(&self) {} }\nenum E { chip }",
            vec![1, 2, 3, 4],
        ),
        (
            "demo.swift",
            "struct Obj { let chip: Int }\nprotocol T { func chip() }\nextension Obj { func chip() {} }\nenum E { case chip }",
            vec![1, 2, 3, 4],
        ),
        (
            "demo.luau",
            "function M.chip() end\nM.chip = function() end\nfunction M:chip() end\nM.chip()",
            vec![1, 2, 3],
        ),
    ];
    for (path, source, lines) in fixtures {
        let answer = in_memory(
            &[(path, source)],
            &query(path, "chip", NameAsk::Definition, 99, 0),
        );
        assert_eq!(
            answer.points(),
            lines
                .into_iter()
                .map(|line| (path, line, true))
                .collect::<Vec<_>>(),
            "{path}"
        );
    }
}

#[test]
fn resolves_uses_in_the_binding_scope_without_nested_shadows() {
    let files = [
        (
            "demo.ts",
            "const chip = 1;\nfunction f(chip: number) {\n  print(chip);\n  { const { chip } = other; print(chip); }\n  print(chip);\n  other.chip;\n}\nprint(chip);",
        ),
        ("other.ts", "export const chip = 0;"),
    ];
    let answer = in_memory(&files, &query("demo.ts", "chip", NameAsk::Definition, 3, 8));
    assert_eq!(answer.heading.certainty, Certainty::Exact);
    assert_eq!(answer.points(), [("demo.ts", 2, true)]);
    let answer = in_memory(
        &files,
        &query("demo.ts", "chip", NameAsk::Definition, 2, 11),
    );
    assert_eq!(answer.heading.ask, NameAsk::Uses);
    assert_eq!(answer.heading.certainty, Certainty::Exact);
    assert_eq!(
        answer.points(),
        [
            ("demo.ts", 2, true),
            ("demo.ts", 3, false),
            ("demo.ts", 5, false)
        ]
    );
}

#[test]
fn resolves_sequential_bindings_and_initializers() {
    for (path, source, use_line, use_column, declaration) in [
        (
            "demo.rs",
            "fn main() {\n  let chip = 1;\n  let chip = chip + 1;\n  use_chip(chip);\n}",
            3,
            13,
            2,
        ),
        (
            "demo.swift",
            "func run() {\n let chip = 1\n if true {\n  let chip = chip + 1\n  print(chip)\n }\n}",
            4,
            13,
            2,
        ),
        (
            "demo.luau",
            "local chip = 1\nlocal chip = chip + 1\nprint(chip)",
            2,
            13,
            1,
        ),
    ] {
        let answer = in_memory(
            &[(path, source)],
            &query(path, "chip", NameAsk::Definition, use_line, use_column),
        );
        assert_eq!(answer.heading.certainty, Certainty::Exact, "{path}");
        assert_eq!(answer.points(), [(path, declaration, true)], "{path}");
    }
}

#[test]
fn follows_relative_imports_through_aliases_stars_and_svelte_components() {
    let files = [
        (
            "app.svelte",
            "<script lang=\"ts\">import { Button as Chip } from './button.svelte';</script>\n<Chip/>",
        ),
        (
            "button.svelte",
            "<script module>export function Button(){};</script>",
        ),
        ("screen.tsx", "import { Chip } from './index';\n<Chip />;"),
        ("index.ts", "export * from './barrel';"),
        ("barrel.ts", "export { Button as Chip } from './widget.js';"),
        ("widget.ts", "export function Button() {}"),
        ("other.ts", "export function Chip() {}"),
    ];
    for (path, column, expected) in [
        ("app.svelte", 1, "button.svelte"),
        ("screen.tsx", 1, "widget.ts"),
    ] {
        let answer = in_memory(&files, &query(path, "Chip", NameAsk::Definition, 2, column));
        assert_eq!(answer.heading.certainty, Certainty::Exact, "{path}");
        assert_eq!(answer.points(), [(expected, 1, true)], "{path}");
        assert_eq!(
            &answer.sites[0].text
                [answer.sites[0].name.start as usize..answer.sites[0].name.end as usize],
            "Button"
        );
    }
}

#[test]
fn declaration_in_the_same_esm_is_exact_but_member_and_exported_uses_are_not() {
    let files = [
        (
            "demo.ts",
            "const chip = 0;\nexport function stick() { return chip; }\nother.chip;\nexport const more = 0;",
        ),
        ("other.ts", "export const chip = 1;\nconst a = more;"),
    ];
    let exact = in_memory(
        &files,
        &query("demo.ts", "chip", NameAsk::Definition, 2, 33),
    );
    assert_eq!(exact.heading.certainty, Certainty::Exact);
    assert_eq!(exact.points(), [("demo.ts", 1, true)]);
    let private = in_memory(&files, &query("demo.ts", "chip", NameAsk::Definition, 1, 6));
    assert_eq!(private.heading.ask, NameAsk::Uses);
    assert_eq!(private.heading.certainty, Certainty::Exact);
    assert_eq!(
        private.points(),
        [("demo.ts", 1, true), ("demo.ts", 2, false)]
    );
    let member = in_memory(&files, &query("demo.ts", "chip", NameAsk::Definition, 3, 6));
    assert_eq!(member.heading.certainty, Certainty::ByName);
    assert_eq!(
        member.points(),
        [("demo.ts", 1, true), ("other.ts", 1, true)]
    );
    let exported = in_memory(
        &files,
        &query("demo.ts", "more", NameAsk::Definition, 4, 13),
    );
    assert_eq!(exported.heading.ask, NameAsk::Uses);
    assert_eq!(exported.heading.certainty, Certainty::ByName);
    assert_eq!(
        exported.points(),
        [("demo.ts", 4, true), ("other.ts", 2, false)]
    );
}

#[test]
fn namespace_import_resolves_only_an_unshadowed_qualifier() {
    let files = [
        (
            "demo.ts",
            "import * as Parts from './parts';\nParts.chip;\nfunction f(Parts: any) { Parts.chip; }",
        ),
        ("parts.ts", "export const chip = 1;"),
        ("other.ts", "export const chip = 2;"),
    ];
    let exact = in_memory(&files, &query("demo.ts", "chip", NameAsk::Definition, 2, 6));
    assert_eq!(exact.heading.certainty, Certainty::Exact);
    assert_eq!(exact.points(), [("parts.ts", 1, true)]);
    let shadowed = in_memory(
        &files,
        &query("demo.ts", "chip", NameAsk::Definition, 3, 31),
    );
    assert_eq!(shadowed.heading.certainty, Certainty::ByName);
    assert_eq!(
        shadowed.points(),
        [("other.ts", 1, true), ("parts.ts", 1, true)]
    );
}

#[test]
fn svelte_directive_property_is_not_an_exact_lexical_use() {
    let files = [
        (
            "demo.svelte",
            "<script>export let chip = 1;</script>\n<Component bind:chip={value} />",
        ),
        ("other.ts", "export const chip = 2;"),
    ];
    let answer = in_memory(
        &files,
        &query("demo.svelte", "chip", NameAsk::Definition, 2, 16),
    );
    assert_eq!(answer.heading.certainty, Certainty::ByName);
    assert_eq!(
        answer.points(),
        [("demo.svelte", 1, true), ("other.ts", 1, true)]
    );
}

#[test]
fn import_cycles_do_not_prove_a_definition() {
    let files = [
        ("main.ts", "import { chip } from './x';\nchip;"),
        ("x.ts", "export * from './y';"),
        ("y.ts", "export * from './x';"),
        ("other.ts", "export const chip = 1;"),
    ];
    let answer = in_memory(&files, &query("main.ts", "chip", NameAsk::Definition, 2, 0));
    assert_eq!(answer.heading.certainty, Certainty::ByName);
    assert_eq!(answer.points(), [("other.ts", 1, true)]);
}

#[test]
fn new_version_wins_and_old_is_lazy_except_to_read_an_old_origin() {
    let good = Arc::new(Memory::new([
        ("demo.ts", "holder.chip;"),
        ("new.ts", "export const chip = 1;"),
    ]));
    let missing = Arc::new(Memory::new([("demo.ts", "holder.chip;")]));
    let reads = AtomicUsize::new(0);
    let old = || -> Result<Arc<dyn SourceTree>, PortError> {
        reads.fetch_add(1, Relaxed);
        Ok(Arc::new(Memory::new([
            ("demo.ts", "function f(chip: number) { return chip; }"),
            ("old.ts", "export const chip = 2;"),
        ])))
    };
    let names = Names::default();
    let mut sought = query("demo.ts", "chip", NameAsk::Definition, 1, 7);
    let answer = find(
        &names,
        &sought,
        Versions {
            new: good.clone(),
            old: &old,
            changed: &[],
        },
    );
    assert_eq!(answer.heading.side, Side::New);
    assert_eq!(answer.points(), [("new.ts", 1, true)]);
    assert_eq!(reads.load(Relaxed), 0);
    let answer = find(
        &names,
        &sought,
        Versions {
            new: missing,
            old: &old,
            changed: &[],
        },
    );
    assert_eq!(answer.heading.side, Side::Old);
    assert_eq!(answer.points(), [("demo.ts", 1, true), ("old.ts", 1, true)]);
    sought.side = Side::Old;
    sought.column = 34;
    let answer = find(
        &names,
        &sought,
        Versions {
            new: good,
            old: &old,
            changed: &[],
        },
    );
    assert_eq!(answer.heading.side, Side::Old);
    assert_eq!(answer.heading.certainty, Certainty::Exact);
    assert_eq!(answer.points(), [("demo.ts", 1, true)]);
    assert_eq!(reads.load(Relaxed), 2);
}

#[test]
fn a_key_defines_only_where_the_object_is_declared() {
    let path = "demo.ts";
    let source = "const limits = { chip: 1, deep: { chip: 2 } } as const;\nexport default { chip: 3 };\nsend({ chip: 4 });\nfunction run() {\n  const body = { chip: 5 };\n  return { chip: () => 6 };\n}\nconst rows = [{ chip: 7 }];";
    let answer = in_memory(
        &[(path, source)],
        &query(path, "chip", NameAsk::Definition, 99, 0),
    );
    assert_eq!(answer.points(), [1, 1, 2, 6].map(|line| (path, line, true)));
}

#[test]
fn uses_of_a_name_declared_nowhere_start_with_the_first_file() {
    let files: Vec<(String, String)> = (0..2_000)
        .map(|n| (format!("{n:04}.ts"), format!("lib.chip({n});")))
        .collect();
    let names = Names::default();
    let mut read_before_first = None;
    names
        .find(
            &query("0000.ts", "chip", NameAsk::Uses, 1, 4),
            &Versions {
                new: Arc::new(Memory::new(
                    files.iter().map(|(p, s)| (p.as_str(), s.as_str())),
                )),
                old: &|| panic!("the old version is not needed"),
                changed: &[],
            },
            &AtomicBool::new(false),
            &mut |event| {
                if matches!(event, NameEvent::Heading(_)) {
                    read_before_first.get_or_insert(names.stats().files_read);
                }
            },
        )
        .unwrap();
    assert_eq!(read_before_first, Some(1));
}

#[test]
fn uses_without_any_definition_search_the_origin_side() {
    let mut sought = query("demo.ts", "chip", NameAsk::Uses, 1, 4);
    sought.side = Side::Old;
    let answer = find(
        &Names::default(),
        &sought,
        Versions {
            new: Arc::new(Memory::new([("demo.ts", "new.chip;")])),
            old: &|| {
                Ok(Arc::new(Memory::new([
                    ("demo.ts", "old.chip;"),
                    ("old.ts", "use(other.chip);"),
                ])))
            },
            changed: &[],
        },
    );
    assert_eq!(answer.heading.side, Side::Old);
    assert_eq!(
        answer.points(),
        [("demo.ts", 1, false), ("old.ts", 1, false)]
    );
    assert_eq!(&*answer.sites[0].text, "old.chip;");
}

#[test]
fn stable_stream_orders_origin_then_changed_then_path_then_position() {
    let files = [
        ("zz.ts", "exports.chip;\nconst chip = 3;\nexports.chip;"),
        ("a.ts", "export const chip = 0;"),
        ("b.ts", "export const chip = 1;"),
        ("m.ts", "export const chip = 2;"),
        ("t.rs", "fn chip() {}"),
    ];
    let changed = [RepoPath::new("m.ts"), RepoPath::new("b.ts")];
    let expected = [
        ("zz.ts", 1, false),
        ("zz.ts", 2, true),
        ("zz.ts", 3, false),
        ("b.ts", 1, true),
        ("m.ts", 1, true),
        ("a.ts", 1, true),
    ];
    for _ in 0..5 {
        let answer = find(
            &Names::default(),
            &query("zz.ts", "chip", NameAsk::Uses, 1, 8),
            Versions {
                new: Arc::new(Memory::new(files)),
                old: &|| panic!("has definitions in new"),
                changed: &changed,
            },
        );
        assert_eq!(answer.points(), expected);
    }
}

#[test]
fn cancellation_stops_emission_during_read_and_after_heading() {
    let stop = Arc::new(AtomicBool::new(false));
    let files = [("demo.ts", "const chip = 1;\nchip;")];
    let sought = query("demo.ts", "chip", NameAsk::Uses, 2, 0);
    let mut tree = Memory::new(files);
    tree.cancel_on_read = Some(stop.clone());
    let names = Names::default();
    let cancelled = names
        .find(
            &sought,
            &Versions {
                new: Arc::new(tree),
                old: &|| panic!("stopped"),
                changed: &[],
            },
            &stop,
            &mut |_| panic!("stopped"),
        )
        .unwrap();
    assert_eq!(cancelled, NameEnd::Stopped);
    stop.store(false, Relaxed);
    let mut events = 0;
    let cancelled = names
        .find(
            &sought,
            &Versions {
                new: Arc::new(Memory::new(files)),
                old: &|| panic!("has definitions in new"),
                changed: &[],
            },
            &stop,
            &mut |event| {
                assert!(matches!(event, NameEvent::Heading(_)));
                events += 1;
                stop.store(true, Relaxed);
            },
        )
        .unwrap();
    assert_eq!((events, cancelled), (1, NameEnd::Stopped));
}

#[test]
fn cap_looks_one_site_ahead_and_never_extends_the_ordered_prefix() {
    let source = format!(
        "export const chip = 1;\n{}",
        "chip;\n".repeat(MAX_NAME_SITES - 1)
    );
    let sought = query("a.ts", "chip", NameAsk::Uses, 1, 13);
    let exact = in_memory(&[("a.ts", &source)], &sought);
    let capped = in_memory(&[("a.ts", &source), ("z.ts", "holder.chip;")], &sought);
    assert_eq!(exact.end, NameEnd::Complete);
    assert_eq!(capped.end, NameEnd::Capped);
    assert_eq!(exact.sites.len(), MAX_NAME_SITES);
    assert_eq!(capped.sites, exact.sites);
}

#[test]
fn capping_at_the_first_file_does_not_read_the_rest_of_the_tree() {
    let source = format!(
        "export const chip = 1;\n{}",
        "chip;\n".repeat(MAX_NAME_SITES)
    );
    let tail = (0..2000)
        .map(|i| (format!("z{i}.ts"), format!("use(holder.chip, {i});")))
        .collect::<Vec<_>>();
    let files = std::iter::once(("a.ts", source.as_str())).chain(
        tail.iter()
            .map(|(path, source)| (path.as_str(), source.as_str())),
    );
    let names = Names::default();
    let sought = query("a.ts", "chip", NameAsk::Uses, 1, 13);
    let answer = find(
        &names,
        &sought,
        Versions {
            new: Arc::new(Memory::new(files)),
            old: &|| panic!("has definition"),
            changed: &[],
        },
    );
    assert_eq!(answer.end, NameEnd::Capped);
    assert!(names.stats().files_read < tail.len() / 2);
}

#[test]
fn cache_reuses_unchanged_content_across_paths_and_skips_unversioned_bytes() {
    let sought = query("elsewhere.ts", "chip", NameAsk::Uses, 1, 0);
    let names = Names::default();
    let old = &|| -> Result<Arc<dyn SourceTree>, PortError> { panic!("has definitions in new") };
    let files = [
        ("a.ts", "const chip = 1;"),
        ("b.ts", "use(chip);"),
        ("c.ts", "unrelated;"),
    ];
    for (index, files) in [
        files,
        files,
        [
            ("renamed.ts", files[0].1),
            ("b.ts", "use(chip, 2);"),
            files[2],
        ],
    ]
    .into_iter()
    .enumerate()
    {
        let before = names.stats();
        let answer = find(
            &names,
            &sought,
            Versions {
                new: Arc::new(Memory::new(files)),
                old,
                changed: &[],
            },
        );
        let after = names.stats();
        assert_eq!(after.files_parsed - before.files_parsed, [2, 0, 1][index]);
        assert_eq!(after.files_read - before.files_read, [3, 0, 1][index]);
        assert_eq!(answer.sites.len(), 2);
    }
    let mut tree = Memory::new(files);
    tree.files[0].content = None;
    let tree = Arc::new(tree);
    for _ in 0..2 {
        let before = names.stats();
        find(
            &names,
            &sought,
            Versions {
                new: tree.clone(),
                old,
                changed: &[],
            },
        );
        assert_eq!(names.stats().files_parsed - before.files_parsed, 1);
    }
}

#[test]
fn definition_scan_skips_files_with_only_member_access_hits() {
    let mut owned = (0..100)
        .map(|i| (format!("{i:03}.ts"), format!("data.chip; // {i}")))
        .collect::<Vec<_>>();
    owned.push(("definition.ts".into(), "export const chip = 1;".into()));
    let tree = Arc::new(Memory::new(
        owned
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_str())),
    ));
    let names = Names::default();
    let answer = find(
        &names,
        &query("none.ts", "chip", NameAsk::Definition, 1, 0),
        Versions {
            new: tree,
            old: &|| panic!("has definition"),
            changed: &[],
        },
    );
    assert_eq!(answer.points(), [("definition.ts", 1, true)]);
    assert_eq!(
        (names.stats().files_read, names.stats().files_parsed),
        (101, 1)
    );
}

#[test]
fn preserves_line_text_and_windows_long_lines_on_utf8_boundaries() {
    let code = format!(
        "  const chip = 1;  \n  /*{}*/ chip; /*{}*/",
        "ár".repeat(200),
        "ß".repeat(400)
    );
    let answer = in_memory(
        &[("demo.ts", &code)],
        &query("demo.ts", "chip", NameAsk::Uses, 99, 0),
    );
    assert_eq!(&*answer.sites[0].text, "  const chip = 1;  ");
    let long = &answer.sites[1];
    assert!(long.text.len() < 530);
    assert!(!long.text.contains('\u{fffd}'));
    assert_eq!(
        &long.text[long.name.start as usize..long.name.end as usize],
        "chip"
    );
}

#[test]
fn rust_nested_constants_leave_patterns_unproven() {
    let path = "main.rs";
    let source = "fn chip() {}\nmod inner { const chip: u8 = 1; }\nfn f(input: u8) -> u8 { match input { chip => chip } }";
    let answer = in_memory(&[(path, source)], &at(path, source, "chip", 3, 1));
    assert_eq!(answer.heading.certainty, Certainty::ByName);
}

#[test]
fn svelte_module_script_uses_include_the_instance_and_the_markup() {
    let path = "a.svelte";
    let source = "<script module>\n const chip = 1;\n export {};\n</script>\n<script>\n use(chip);\n</script>\n{chip}";
    let answer = in_memory(&[(path, source)], &at(path, source, "chip", 2, 0));
    assert_eq!(answer.heading.ask, NameAsk::Uses);
    assert_eq!(answer.heading.certainty, Certainty::ByName);
    assert_eq!(
        answer.points(),
        [(path, 2, true), (path, 6, false), (path, 8, false)]
    );
}

#[test]
fn a_file_in_another_encoding_is_not_searched() {
    let source = "import { chip } from './b';\nchip;";
    let mut memory = Memory::new([("a.ts", source), ("b.ts", "export const chip = 1;")]);
    memory.contents[1].extend(b" // \xe9");
    let answer = find(
        &Names::default(),
        &at("a.ts", source, "chip", 2, 0),
        Versions {
            new: Arc::new(memory),
            old: &|| Ok(Arc::new(Memory::new([]))),
            changed: &[],
        },
    );
    assert_eq!(answer.points(), []);
}
