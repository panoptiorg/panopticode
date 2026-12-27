//! The three formats for one small made-up result: `testdata/flow/print/`. Run the tests with `BLESS=1` to write the
//! expected files again after a wanted change.

use super::*;
use std::path::{Path, PathBuf};

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../testdata/flow/print")
}

/// The made-up service. The findings file is packed here, so that the repository has it as text.
fn service(test: &str) -> Service {
    let results =
        std::env::temp_dir().join(format!("panopticode-print-{test}-{}", std::process::id()));
    let folder = results.join("orders");
    std::fs::create_dir_all(&folder).unwrap();
    for file in ["methods.json", "scan.json"] {
        std::fs::copy(data().join("orders").join(file), folder.join(file)).unwrap();
    }
    let packed = std::fs::File::create(folder.join("routes.json.gz")).unwrap();
    let mut packed = flate2::write::GzEncoder::new(packed, flate2::Compression::fast());
    packed
        .write_all(&std::fs::read(data().join("orders/routes.json")).unwrap())
        .unwrap();
    packed.finish().unwrap();
    let service = Service::load(&results, "orders").unwrap();
    std::fs::remove_dir_all(&results).unwrap();
    service
}

fn printed(format: Format, guesses: bool, fail_on: Option<&str>) -> Printed {
    Printed {
        format,
        guesses,
        fail_on: fail_on.map(String::from),
    }
}

fn output(services: &[Service], how: &Printed) -> (i32, String) {
    let mut out = Vec::new();
    let code = routes(services, &[], how, &mut out).unwrap();
    (code, String::from_utf8(out).unwrap())
}

fn expect(file: &str, got: &str) {
    let path = data().join(file);
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(&path, got).unwrap();
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(got, want, "{} differs", path.display());
}

#[test]
fn text_of_strong_routes_and_of_all() {
    let services = [service("text")];
    expect(
        "expected.txt",
        &output(&services, &printed(Format::Text, false, None)).1,
    );
    expect(
        "expected-guesses.txt",
        &output(&services, &printed(Format::Text, true, None)).1,
    );
}

#[test]
fn a_service_without_routes_says_why() {
    let mut empty = [service("empty")];
    empty[0].routes.clear();
    empty[0].others.clear();
    let text = |services: &[Service]| output(services, &printed(Format::Text, true, None)).1;
    let words = text(&empty);
    let where_from =
        "No route found. Requests come in at 2 places (see `panopticode ask starts orders`)";
    assert!(words.contains(where_from), "{words}");
    empty[0].methods.entries.clear();
    let more = &mut empty[0].scan.more;
    more.insert("frontend".into(), json!({"packages": 1, "left_out": 2}));
    let words = text(&empty);
    assert!(words.contains("no gRPC method"), "{words}");
    assert!(words.contains("2 packages were not read"), "{words}");
}

#[test]
fn json_output() {
    let services = [service("json")];
    let got = output(&services, &printed(Format::Json, true, None)).1;
    expect(
        "expected.json",
        &got.replace(env!("CARGO_PKG_VERSION"), "VERSION"),
    );
}

#[test]
fn sarif_output() {
    let services = [service("sarif")];
    let got = output(&services, &printed(Format::Sarif, true, None)).1;
    expect(
        "expected.sarif",
        &got.replace(env!("CARGO_PKG_VERSION"), "VERSION"),
    );
}

#[test]
fn fail_on_counts_shown_routes_without_a_check() {
    let services = [service("fail")];
    let code = |spec: &str, guesses: bool| {
        output(&services, &printed(Format::Text, guesses, Some(spec))).0
    };
    assert_eq!(code("any", false), FAILED_ON);
    assert_eq!(code("sql", false), FAILED_ON);
    // the only route to `exec` has a guess
    assert_eq!(code("exec", false), 0);
    assert_eq!(code("exec", true), FAILED_ON);
    // a class of the rules without a route
    assert_eq!(code("cache", false), 0);
    assert_eq!(code("log_data", false), FAILED_ON);
    assert_eq!(code("sqli-typo", false), 2);
    assert_eq!(code("call", false), 2);

    let service = &services[0];
    let checked = service
        .routes
        .iter()
        .find(|r| r.kind == "file" && r.place.line == 35)
        .unwrap();
    assert!(!FailOn::Any.matches(service, checked));
    let call = service.routes.iter().find(|r| r.kind == "call").unwrap();
    assert!(!FailOn::Any.matches(service, call));
}

#[test]
fn an_id_does_not_change_when_lines_move() {
    let mut service = service("ids");
    let ids = |service: &Service| -> Vec<String> {
        found_routes(service).into_iter().map(|f| f.id).collect()
    };
    let before = ids(&service);
    assert_eq!(before.iter().collect::<BTreeSet<_>>().len(), before.len());
    for route in service.routes.iter_mut().chain(&mut service.others) {
        route.place.line += 100;
        route.entry.line += 100;
    }
    assert_eq!(ids(&service), before);
}

#[test]
fn a_long_text_is_cut() {
    let mut service = service("long");
    let one = service.routes[0].clone();
    for line in 100..200 {
        let mut route = one.clone();
        route.place.line = line;
        service.routes.push(route);
    }
    let text = output(
        std::slice::from_ref(&service),
        &printed(Format::Text, false, None),
    )
    .1;
    let routes = text.lines().filter(|l| l.starts_with("  ")).count();
    assert!(routes < TEXT_LINES, "{text}");
    assert!(text.contains("routes are not listed here"), "{text}");
}

#[test]
fn classes_of_rule_files() {
    let classes = rule_classes([
        "[[sink]]\ncallee = \"a.B\"\nclass = \"exec\"\n",
        "[[class]]\nname = \"log_data\"\n[[sink]]\nclass = \"rpc|pb.A/B|1|c\"\n",
    ]);
    assert_eq!(
        classes.into_iter().collect::<Vec<_>>(),
        ["exec", "log_data"]
    );
}

#[test]
fn one_line_for_one_place() {
    let mut service = service("place");
    let mut again = service
        .routes
        .iter()
        .find(|r| r.kind == "sql")
        .unwrap()
        .clone();
    again.fields[0].name = "Second".into();
    service.routes.push(again);
    let text = output(
        std::slice::from_ref(&service),
        &printed(Format::Text, false, None),
    )
    .1;
    let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("  sql ")).collect();
    assert_eq!(lines.len(), 1, "{text}");
    assert!(lines[0].ends_with("<- ID, Second"), "{text}");
}

#[test]
fn a_long_field_list_is_cut() {
    let long = "a".repeat(60);
    assert_eq!(
        field_list(&[&long, &long, "b"]),
        format!("{long} and 2 more")
    );
    assert_eq!(field_list(&["a", "b"]), "a, b");
}

#[test]
fn fields_of_a_called_method_that_arrive_in_the_same_way_are_one_line() {
    let mut service = service("calls");
    let first = service
        .routes
        .iter()
        .find(|r| r.kind == "call")
        .unwrap()
        .clone();
    let with = |field: &str, level| {
        let mut route = first.clone();
        route.called = Some(("pb.Billing/Charge".into(), field.into()));
        route.level = level;
        route
    };
    service.routes.push(with("Memo", first.level));
    service.routes.push(with("Total", Level::Likely));
    let text = output(
        std::slice::from_ref(&service),
        &printed(Format::Text, false, None),
    )
    .1;
    let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("  call ")).collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(
        lines[0].ends_with("to pb.Billing/Charge: Payer <- Email, Memo <- Email"),
        "{text}"
    );
    assert!(
        lines[1].ends_with("to pb.Billing/Charge: Total <- Email  [likely]"),
        "{text}"
    );
}

#[test]
fn sarif_paths_start_at_the_root_of_the_repository() {
    let mut service = service("folder");
    service.scan.folder = "services/orders/".into();
    let found = found_routes(&service);
    let route = found.iter().find(|f| f.route.kind == "sql").unwrap();
    let result = sarif_result(&service, route, false);
    let end = &result["locations"][0]["physicalLocation"]["artifactLocation"];
    assert_eq!(end["uri"], "services/orders/app/store.go");
    // a file of a library is in the module cache, not in the repository
    let library = found
        .iter()
        .find(|f| f.route.place.file.contains("lib@"))
        .unwrap();
    let result = sarif_result(&service, library, false);
    let end = &result["locations"][0]["physicalLocation"]["artifactLocation"];
    assert_eq!(end["uri"], "acme.com/lib@v1.2.0/trace.go");
}

/// A guess has no line of its own. GitHub does not show a step without a file.
#[test]
fn each_sarif_step_has_a_place() {
    let mut service = service("sarif-step");
    let found = found_routes(&service);
    let finding = found
        .iter()
        .find(|f| service.steps(f.route.finding).len() > 1)
        .unwrap()
        .route
        .finding;
    drop(found);
    let guess = |n: usize| crate::scan::results::Hop {
        kind: "cut".into(),
        function: "app.f".into(),
        place: crate::scan::results::Place::default(),
        text: format!("a guess {n}"),
    };
    let first = service.hops.len() as u32;
    service.hops.extend([guess(1), guess(2)]);
    let route = &mut service.findings[finding].route;
    route.insert(0, first);
    route.push(first + 1);

    let found = found_routes(&service);
    let found = found.iter().find(|f| f.route.finding == finding).unwrap();
    let result = sarif_result(&service, found, false);
    let steps = result["codeFlows"][0]["threadFlows"][0]["locations"]
        .as_array()
        .unwrap();
    let place = |i: usize| &steps[i]["location"]["physicalLocation"];
    let last = steps.len() - 1;
    assert!(steps
        .iter()
        .all(|s| s["location"]["physicalLocation"]["artifactLocation"]["uri"].is_string()));
    assert_eq!(
        place(0),
        place(1),
        "the first step has the place of the next"
    );
    assert_eq!(place(last), place(last - 1));
    let text = &steps[last]["location"]["message"]["text"];
    assert_eq!(text, "app.f: a guess 2");
}

#[test]
fn the_path_of_a_library_file_begins_at_its_package() {
    let of = library_path;
    assert_eq!(of("node_modules/@acme/log/a.js"), Some("@acme/log/a.js"));
    assert_eq!(of("web/node_modules/a/node_modules/b/c.js"), Some("b/c.js"));
    assert_eq!(
        of("/go/pkg/mod/acme.com/lib@v1.2.0/log.go"),
        Some("acme.com/lib@v1.2.0/log.go")
    );
}

#[test]
fn a_file_of_the_service_has_no_library_path() {
    for file in [
        "src/a.ts",
        "old_node_modules/a.js",
        "src/mod/a@b.go",
        "/home/shop/mod/a.go",
    ] {
        assert_eq!(library_path(file), None, "{file}");
    }
}

#[test]
fn sarif_gives_each_file_the_folder_that_it_is_in() {
    let base = |file: &str| {
        let place = physical("web/", file, 3);
        let at = &place["artifactLocation"];
        (
            at["uri"].as_str().unwrap().to_string(),
            at["uriBaseId"].as_str().map(str::to_string),
        )
    };
    let root = Some("%SRCROOT%".to_string());
    assert_eq!(base("src/a.ts"), ("web/src/a.ts".into(), root.clone()));
    assert_eq!(
        base("node_modules/log/a.js"),
        ("web/node_modules/log/a.js".into(), root.clone())
    );
    assert_eq!(
        base("../node_modules/log/a.js"),
        ("node_modules/log/a.js".into(), root)
    );
    let cache = Some("GOMODCACHE".to_string());
    let file = "/go/pkg/mod/acme.com/lib@v1.2.0/log.go";
    assert_eq!(base(file), ("acme.com/lib@v1.2.0/log.go".into(), cache));
    assert_eq!(
        base("/usr/go/src/strings/a.go"),
        ("file:///usr/go/src/strings/a.go".into(), None)
    );
}
