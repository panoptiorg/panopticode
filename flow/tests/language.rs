//! What the language of a file allows (`Language` in the manifest). A frontend
//! states it, and it counts for the functions of its files only.

mod small;
use flow::ir::*;
use flow::proto;
use prost::Message as _;
use small::*;

const NOTHING: Language = Language {
    free_arguments: false,
    types_by_shape: false,
    named_interface_is_object: false,
};

const TEXTS: &str = r#"
[[sink]]
callee = "text.Do"
arg = 0
class = "text"
text_only = true
accepts = ["remote"]
"#;

/// The facts of one file: a function for each name.
fn file(names: &[&str], language: Option<proto::Language>) -> proto::FlowPackage {
    let mut strings = vec![String::new()];
    let mut functions = Vec::new();
    for name in names {
        strings.push(name.to_string());
        functions.push(proto::FlowFunction {
            iid: format!("iid of {name}"),
            symbol: strings.len() as u32 - 1,
            body: proto::BodyState::BodyAnalysed as i32,
            ..Default::default()
        });
    }
    proto::FlowPackage {
        manifest: Some(proto::Manifest {
            language,
            schema_version: 1,
            frontend: "test".into(),
            frontend_version: "0".into(),
            facts: (1..=15).collect(),
        }),
        package: "p".into(),
        types: vec![String::new()],
        consts: vec![String::new()],
        strings,
        functions,
        ..Default::default()
    }
}

/// For each function: its name, its language, and if it is of a library.
fn loaded(test: &str, files: &[proto::FlowPackage]) -> Vec<(String, Language, bool)> {
    let folder = std::env::temp_dir().join(format!("flow-language-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    for (i, f) in files.iter().enumerate() {
        std::fs::write(folder.join(format!("{i}.pb")), f.encode_to_vec()).unwrap();
    }
    let p = flow::load::load(&folder).expect("loads");
    let _ = std::fs::remove_dir_all(&folder);
    let all = p
        .funcs
        .iter()
        .map(|f| (f.name.clone(), f.language, f.is_library));
    all.collect()
}

#[test]
fn a_file_without_a_language_allows_nothing() {
    for (test, stated) in [
        ("absent", None),
        ("empty", Some(proto::Language::default())),
    ] {
        let all = loaded(test, &[file(&["node_modules/a.js:f"], stated)]);
        assert_eq!(all, [("node_modules/a.js:f".to_string(), NOTHING, false)]);
    }
}

#[test]
fn each_statement_counts_for_itself() {
    let one =
        |test: &str, stated: proto::Language| loaded(test, &[file(&["f"], Some(stated))])[0].1;
    let stated = proto::Language {
        free_arguments: true,
        ..Default::default()
    };
    assert_eq!(
        one("free", stated),
        Language {
            free_arguments: true,
            ..NOTHING
        }
    );
    let stated = proto::Language {
        types_by_shape: true,
        ..Default::default()
    };
    assert_eq!(
        one("shape", stated),
        Language {
            types_by_shape: true,
            ..NOTHING
        }
    );
    let stated = proto::Language {
        named_interface_is_object: true,
        ..Default::default()
    };
    assert_eq!(
        one("object", stated),
        Language {
            named_interface_is_object: true,
            ..NOTHING
        }
    );
}

#[test]
fn a_library_folder_is_the_start_of_the_name() {
    let stated = proto::Language {
        library_folders: vec![String::new(), "node_modules/".into()],
        ..Default::default()
    };
    let names = [
        "node_modules/a/index.js:f",
        "src/node_modules/a.ts:f",
        "src/a.ts:f",
    ];
    let all = loaded("folders", &[file(&names, Some(stated))]);
    let of_library = all.iter().filter(|f| f.2).map(|f| f.0.as_str());
    assert_eq!(of_library.collect::<Vec<_>>(), [names[0]]);
    assert!(all.iter().all(|f| f.1 == NOTHING));
}

#[test]
fn two_files_of_one_program_can_have_different_languages() {
    let stated = proto::Language {
        free_arguments: true,
        library_folders: vec!["lib/".into()],
        ..Default::default()
    };
    let mut second = file(&["lib/b:f"], Some(stated));
    second.package = "q".into();
    let all = loaded("two", &[file(&["lib/a:f"], None), second]);
    let free = Language {
        free_arguments: true,
        ..NOTHING
    };
    let want = [
        ("lib/a:f".to_string(), NOTHING, false),
        ("lib/b:f".to_string(), free, true),
    ];
    assert_eq!(all, want);
}

/// Each object has one of two functions in its field `run`, and `main` calls
/// the field with a text. `one` shows its parameter, `two` has the parameters
/// `takes`.
fn call_of_a_field(
    language: Language,
    takes: &[(Class, &str)],
    gives: (Class, &str),
) -> Vec<String> {
    let mut p = Program::new();
    p.set_language(language);
    let typed = |p: &mut Program, b: &mut FuncBuilder, n: NodeId, name: &str| {
        let t = p.type_id(name);
        b.typed(n, t)
    };
    for name in ["api.First", "api.Second"] {
        p.field_def(name, "id", "");
    }
    let run = p.field("run");
    let text = p.field("text");
    for (name, sink, takes) in [("one", "one.Do", &[gives][..]), ("two", "two.Do", takes)] {
        let f = add(&mut p, name, |p, b| {
            let mut first = None;
            for ((class, of), i) in takes.iter().zip(0..) {
                let x = b.param(i, *class);
                typed(p, b, x, of);
                first = first.or(Some(x));
            }
            let x = b.local(S);
            b.load(first.expect("a parameter"), text, x);
            show(p, b, sink, x);
        });
        add(&mut p, &format!("new {name}"), |_, b| {
            let (o, r) = (b.local(P), b.ret(0, P));
            let v = b.func_ref(f);
            b.store(v, run, o);
            b.copy(o, r);
        });
    }
    let handle = p.declare("handle");
    let mut b = FuncBuilder::new(handle, "handle");
    let this = b.receiver(P);
    let f = b.local(F);
    b.load(this, run, f);
    let x = b.local(gives.0);
    typed(&mut p, &mut b, x, gives.1);
    let s = data(&mut p, &mut b);
    b.store(s, text, x);
    b.call_value(f, &[x], &[]);
    b.finish(&mut p);
    ends(&p, "")
}

const FIRST: (Class, &str) = (P, "api.First");
const SECOND: (Class, &str) = (P, "api.Second");

#[test]
fn with_free_arguments_a_call_can_give_fewer_than_the_function_has() {
    let free = Language {
        free_arguments: true,
        ..NOTHING
    };
    assert_eq!(call_of_a_field(NOTHING, &[FIRST, (S, "")], FIRST), ["one"]);
    assert_eq!(
        call_of_a_field(free, &[FIRST, (S, "")], FIRST),
        ["one", "two"]
    );
}

#[test]
fn free_arguments_alone_still_compare_the_names_of_the_types() {
    let free = Language {
        free_arguments: true,
        ..NOTHING
    };
    assert_eq!(call_of_a_field(free, &[SECOND], FIRST), ["one"]);
}

#[test]
fn types_by_shape_let_a_type_with_another_name_fit() {
    let both = Language {
        free_arguments: true,
        types_by_shape: true,
        ..NOTHING
    };
    assert_eq!(call_of_a_field(both, &[SECOND], FIRST), ["one", "two"]);
}

#[test]
fn types_by_shape_say_nothing_about_a_language_with_exact_arguments() {
    let shape = Language {
        types_by_shape: true,
        ..NOTHING
    };
    assert_eq!(call_of_a_field(shape, &[SECOND], FIRST), ["one"]);
}

/// The class of the ends when a value of this class and type gets data, and a
/// rule for texts only gets the value.
fn text_end(language: Language, class: Class, name: &str) -> Vec<String> {
    let mut p = Program::new();
    p.set_language(language);
    add(&mut p, "main", |p, b| {
        let s = data(p, b);
        let x = library(p, b, "lib.parse", &[s], class);
        let t = p.type_id(name);
        b.typed(x, t);
        show(p, b, "text.Do", x);
    });
    ends(&p, TEXTS)
}

#[test]
fn an_interface_with_a_name_can_be_an_object_and_no_text() {
    let object = Language {
        named_interface_is_object: true,
        ..NOTHING
    };
    assert_eq!(text_end(NOTHING, ANY, "api.User"), ["text"]);
    assert_eq!(text_end(object, ANY, "api.User"), Vec::<String>::new());
    assert_eq!(text_end(object, ANY, ""), ["text"], "a type without a name");
    assert_eq!(text_end(object, S, "string"), ["text"]);
}

#[test]
fn bytes_are_an_object_in_such_a_language_too() {
    let object = Language {
        named_interface_is_object: true,
        ..NOTHING
    };
    assert_eq!(text_end(NOTHING, Class::TypeBytes, "Buffer"), ["text"]);
    assert_eq!(
        text_end(object, Class::TypeBytes, "Buffer"),
        Vec::<String>::new()
    );
}

/// `lib.send(address)`, where a row is for the field `url` of an object.
fn field_of_a_text(language: Language, class: Class) -> Vec<String> {
    let mut p = Program::new();
    p.set_language(language);
    add(&mut p, "main", |p, b| {
        let s = data(p, b);
        let x = b.local(class);
        b.derive(s, x, proto::DeriveHow::DeriveOther);
        show(p, b, "lib.send", x);
    });
    ends(
        &p,
        "[[sink]]\ncallee = \"lib.send\"\narg = 0\npath = \"<object#url>\"\nclass = \"url\"\naccepts = [\"remote\"]\n",
    )
}

#[test]
fn a_text_has_no_fields_where_a_function_takes_a_text_or_an_object() {
    let object = Language {
        named_interface_is_object: true,
        ..NOTHING
    };
    assert_eq!(field_of_a_text(object, S), Vec::<String>::new());
    assert_eq!(field_of_a_text(object, ANY), ["url"], "it can be an object");
    assert_eq!(field_of_a_text(NOTHING, S), ["url"]);
}
