//! A sink row with `text_only = true`: a query function takes a text, or an
//! object with the values to look for. Only a text is an end, also when the
//! value comes to the call through other functions.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const RULES: &str = r#"
[[class]]
name = "sql"

[[source]]
callee = "src.Get"
out = "Return(0)"

[[sink]]
callee = "(orm.DB).Where"
arg = 1
class = "sql"
text_only = true
"#;

/// The condition that the program looks for.
#[derive(Clone, Copy, Debug)]
enum Condition {
    /// `in`
    Text,
    /// `&User{Name: in}`, or a map or a list that holds `in`
    Object(Class),
    /// `in` or `&User{Name: in}`: both are given to one variable
    TextOrObject,
    /// `&User{Name: in}` or `Order{Name: in}`: both are given to one variable
    TwoObjects,
    /// the result of `src.Any`, whose type is `any`
    NotKnown,
}

const OBJECTS: [Condition; 5] = [
    Condition::Object(Class::TypeStruct),
    Condition::Object(Class::TypeStructPointer),
    Condition::Object(Class::TypeMap),
    Condition::Object(Class::TypeCollection),
    Condition::TwoObjects,
];
const TEXTS: [Condition; 3] = [
    Condition::Text,
    Condition::TextOrObject,
    Condition::NotKnown,
];

/// How the condition comes to `Where`, whose parameter has the type `any`.
#[derive(Clone, Copy, Debug)]
enum Way {
    /// `db.Where(v)`
    Direct,
    /// `find(v)`, and `find` has a parameter of the type `any`
    Helper,
    /// `outer(v)`, and `outer` calls `find`
    TwoHelpers,
    /// `db.Where(same(v))`, and `same` takes and returns an `any`
    Returned,
    /// `run(&Query{Condition: v})`, and `run` gives the field to `Where`
    Field,
}

const WAYS: [Way; 5] = [
    Way::Direct,
    Way::Helper,
    Way::TwoHelpers,
    Way::Returned,
    Way::Field,
];

const ANY: Class = Class::TypeInterface;

fn call_where(p: &mut Program, b: &mut FuncBuilder, condition: NodeId) {
    let db = b.local(Class::TypeStructPointer);
    let find = p.extern_callee("(orm.DB).Where");
    b.call(Disp::Static, static_call(find), true, &[db, condition], &[]);
}

/// A function with one parameter that gives the value to `Where`.
fn helper(p: &mut Program, name: &str, field: Option<Content>) -> Callee {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let condition = match field {
        None => b.param(0, ANY),
        Some(field) => {
            let query = b.param(0, Class::TypeStructPointer);
            let condition = b.local(ANY);
            b.load(query, field, condition);
            condition
        }
    };
    call_where(p, &mut b, condition);
    b.finish(p);
    Callee::Func(id)
}

/// A function that gives its parameter to `next`.
fn outer(p: &mut Program, next: Callee) -> Callee {
    let id = p.declare("outer");
    let mut b = FuncBuilder::new(id, "outer");
    let condition = b.param(0, ANY);
    b.call(Disp::Static, static_call(next), false, &[condition], &[]);
    b.finish(p);
    Callee::Func(id)
}

/// A function that returns its parameter.
fn same(p: &mut Program) -> Callee {
    let id = p.declare("same");
    let mut b = FuncBuilder::new(id, "same");
    let value = b.param(0, ANY);
    let result = b.ret(0, ANY);
    b.copy(value, result);
    b.finish(p);
    Callee::Func(id)
}

/// Writes the condition into `to`, a variable of the type `any`.
fn write(p: &mut Program, b: &mut FuncBuilder, condition: Condition, to: NodeId) {
    let mut call = |p: &mut Program, name: &str, class: Class| {
        let callee = p.extern_callee(name);
        b.call(Disp::Static, static_call(callee), false, &[], &[class])
            .1[0]
    };
    if let Condition::NotKnown = condition {
        let input = call(p, "src.Any", ANY);
        b.copy(input, to);
        return;
    }
    let input = call(p, "src.Get", Class::TypeString);
    b.typed(input, p.type_id("string"));
    let objects: &[(&str, Class)] = match condition {
        Condition::Object(class) => &[("app.User", class)],
        Condition::TwoObjects => &[
            ("app.User", Class::TypeStructPointer),
            ("app.Order", Class::TypeStruct),
        ],
        Condition::TextOrObject => &[("app.User", Class::TypeStructPointer)],
        Condition::Text | Condition::NotKnown => &[],
    };
    for (name, class) in objects {
        let object = b.local(*class);
        b.typed(object, p.type_id(name));
        b.store(input, p.field("Name"), object);
        b.copy(object, to);
    }
    if let Condition::Text | Condition::TextOrObject = condition {
        b.copy(input, to);
    }
}

/// The number of routes to the call of `Where`.
fn routes(rules: &str, condition: Condition, way: Way) -> usize {
    let mut p = Program::new();
    let id = p.declare("main");
    let mut b = FuncBuilder::new(id, "main");
    let value = b.local(ANY);
    write(&mut p, &mut b, condition, value);
    match way {
        Way::Direct => call_where(&mut p, &mut b, value),
        Way::Helper => {
            let find = helper(&mut p, "find", None);
            b.call(Disp::Static, static_call(find), false, &[value], &[]);
        }
        Way::TwoHelpers => {
            let find = helper(&mut p, "find", None);
            let outer = outer(&mut p, find);
            b.call(Disp::Static, static_call(outer), false, &[value], &[]);
        }
        Way::Returned => {
            let same = same(&mut p);
            let result = b
                .call(Disp::Static, static_call(same), false, &[value], &[ANY])
                .1[0];
            call_where(&mut p, &mut b, result);
        }
        Way::Field => {
            let field = p.field("Condition");
            let run = helper(&mut p, "run", Some(field));
            let query = b.local(Class::TypeStructPointer);
            b.store(value, field, query);
            b.call(Disp::Static, static_call(run), false, &[query], &[]);
        }
    }
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(rules, &mut p).expect("the rules load");
    let mut solver = Solver::<CheapestSet>::new(&p, &cat);
    solver.solve_all();
    solver.findings().len()
}

/// The rules with a second start that gives a value of the type `any`.
fn rules() -> String {
    format!("{RULES}\n[[source]]\ncallee = \"src.Any\"\nout = \"Return(0)\"\n")
}

#[test]
fn a_text_is_an_end() {
    for way in WAYS {
        for condition in TEXTS {
            assert_eq!(routes(&rules(), condition, way), 1, "{condition:?} {way:?}");
        }
    }
}

#[test]
fn an_object_with_values_is_no_end() {
    let all = rules().replace("text_only = true", "");
    for way in WAYS {
        for condition in OBJECTS {
            assert_eq!(routes(&rules(), condition, way), 0, "{condition:?} {way:?}");
            // the key does this
            assert!(routes(&all, condition, way) > 0, "{condition:?} {way:?}");
        }
    }
}
