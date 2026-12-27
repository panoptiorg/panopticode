//! The rows of a rule file that are for a frontend: each key goes to the
//! frontend as it is, and a wrong row is an error that says what is wrong.

use flow::frontend_rows::Rows;
use serde_json::json;

/// The rows of this text as the frontend gets them.
fn rows(text: &str) -> serde_json::Value {
    serde_json::to_value(Rows::of(&[text]).expect(text)).unwrap()
}

fn error(text: &str) -> String {
    match Rows::of(&[text]) {
        Ok(_) => panic!("no error: {text}"),
        Err(e) => e,
    }
}

/// Each case: the lines of one row of this kind, and the end of the error.
fn errors(kind: &str, cases: &[(&str, &str)]) {
    for (lines, want) in cases {
        let e = error(&format!("[[{kind}]]\n{lines}"));
        assert!(
            e.trim_end().ends_with(want),
            "{lines}\n got: {e}\nwant: {want}"
        );
    }
}

#[test]
fn each_key_of_an_entry_row_goes_to_the_frontend() {
    let text = r#"
        [[entry]]
        callee = "web.Server.on"
        handler = "Arg(1).<object#handler>"
        event = "request"
        parameters = 2
        gives = ["web.Request", ""]
        request = [0]
        kind = "http"
        method = "Arg(0).<object#method>"
        address = "Arg(0).<object#path>"

        [[entry]]
        decorator = "web.Get"
        under = "web.Controller"
        kind = "http"

        [[entry]]
        type = "web.Handler"
        gives = ["web.Request"]

        [[entry]]
        callee = "web.Server.use"
        kind = "http"
        address = "Arg(0)"
        before = true
    "#;
    let want = json!([
        {
            "callee": "web.Server.on", "handler": "Arg(1).<object#handler>", "event": "request",
            "parameters": 2, "gives": ["web.Request", ""], "request": [0], "kind": "http",
            "method": "Arg(0).<object#method>", "address": "Arg(0).<object#path>",
        },
        {"decorator": "web.Get", "under": "web.Controller", "kind": "http", "gives": [], "request": []},
        {"type": "web.Handler", "gives": ["web.Request"], "request": []},
        {
            "callee": "web.Server.use", "kind": "http", "address": "Arg(0)", "before": true,
            "gives": [], "request": [],
        },
    ]);
    assert_eq!(rows(text)["entry"], want);
}

#[test]
fn each_key_of_a_row_for_a_client_goes_to_the_frontend() {
    let text = r#"
        [[client]]
        callee = "web.send"
        address = "Arg(0)"
        base = "Arg(1).<object#base>"
        host = ["Arg(1).<object#host>", "Arg(1).<object#hostname>"]
        method = "Arg(1).<object#method>"
        body = "Arg(2)"
        query = "Arg(1).<object#query>"
        headers = "Arg(1).<object#headers>"
        answer = "Return(0).<object#data>"

        [[client]]
        callee = "web.Request.set"
        request = "Arg(0)"
        name = "Arg(1)"
        headers = "Arg(2)"

        [[client]]
        callee = "graph.useMutation"
        document = "Arg(0)"
        variables = "Arg(0).<object#variables>"
        sends = 'Return(0)["0"]'
    "#;
    let want = json!([
        {
            "callee": "web.send", "address": "Arg(0)", "base": "Arg(1).<object#base>",
            "host": ["Arg(1).<object#host>", "Arg(1).<object#hostname>"],
            "method": "Arg(1).<object#method>", "body": "Arg(2)", "query": "Arg(1).<object#query>",
            "headers": "Arg(1).<object#headers>", "answer": "Return(0).<object#data>",
        },
        {"callee": "web.Request.set", "request": "Arg(0)", "name": "Arg(1)", "headers": "Arg(2)"},
        {
            "callee": "graph.useMutation", "document": "Arg(0)",
            "variables": "Arg(0).<object#variables>", "sends": "Return(0)[\"0\"]",
        },
    ]);
    assert_eq!(rows(text)["client"], want);
}

#[test]
fn each_key_of_the_other_rows_goes_to_the_frontend() {
    let text = r#"
        [[is]]
        name = "log()"
        type = "log.Logger"

        [[parameter]]
        decorator = "web.Param"
        request = true
        type = "web.Id"
        place = "path"

        [[message]]
        type = "web.Request"
        parts = ["<object#body>", "<object#q>", "<object#query>"]
        places = { body = "<object#body>", query = ["<object#q>", "<object#query>"] }
        kind = "http"

        [[answer]]
        type = "web.Response"
        part = "<object#body>"
        result = true

        [[answer]]
        callee = "web.json"
        part = ""

        [[mount]]
        callee = "web.Router.use"
        router = "Arg(1).Parameter(0)"
        address = "Arg(0)"
    "#;
    let all = rows(text);
    assert_eq!(all["is"], json!([{"name": "log()", "type": "log.Logger"}]));
    let parameter =
        json!({"decorator": "web.Param", "request": true, "type": "web.Id", "place": "path"});
    assert_eq!(all["parameter"], json!([parameter]));
    let message = json!({
        "type": "web.Request",
        "parts": ["<object#body>", "<object#q>", "<object#query>"],
        "places": {"body": "<object#body>", "query": ["<object#q>", "<object#query>"]},
        "kind": "http",
    });
    assert_eq!(all["message"], json!([message]));
    let answers = json!([
        {"type": "web.Response", "part": "<object#body>", "result": true},
        {"callee": "web.json", "part": ""},
    ]);
    assert_eq!(all["answer"], answers);
    let mount =
        json!({"callee": "web.Router.use", "router": "Arg(1).Parameter(0)", "address": "Arg(0)"});
    assert_eq!(all["mount"], json!([mount]));
}

#[test]
fn the_error_for_an_entry_row_says_what_is_wrong() {
    let before = "`before` is only for a row with `callee` and `kind`, and without `method`";
    let handler = "`handler` is a place such as \"Arg(1)\" or \"Arg(1).<object#handler>\"";
    let one = "an entry row has `callee`, `decorator` or `type`";
    let cases = [
        ("kind = 'http'", one),
        ("callee = 'a'\ntype = 'b'\nkind = 'http'", one),
        (
            "type = 'a'\nkind = 'http'\nhandler = 'Arg(1)'",
            "for a: `handler` is only for a row with `callee`",
        ),
        (
            "type = 'a'\nkind = 'http'\nevent = 'x'",
            "for a: `event` is only for a row with `callee`",
        ),
        (
            "callee = 'a'\nkind = 'http'\nunder = 'b'",
            "for a: `under` is only for a row with `decorator`",
        ),
        ("decorator = 'a'\nkind = 'http'\nbefore = true", before),
        ("callee = 'a'\ngives = ['b']\nbefore = true", before),
        (
            "callee = 'a'\nkind = 'http'\nmethod = 'GET'\nbefore = true",
            before,
        ),
        (
            "callee = 'a'\nkind = 'http'\nhandler = 'Return(0)'",
            handler,
        ),
        (
            "callee = 'a'\nkind = 'http'\nhandler = 'Arg(1).run'",
            handler,
        ),
        (
            "callee = 'a'\nkind = 'http'\naddress = 'Arg(x)'",
            "for a: Arg(x) is no place",
        ),
        (
            "callee = 'a'\nkind = 'http'\nmethod = 'Arg(0).x'",
            "for a: Arg(0).x is no place",
        ),
        (
            "callee = 'a'\naddress = 'Arg(0)'",
            "for a: `address` and `request` need a `kind`",
        ),
        (
            "callee = 'a'\nrequest = [0]",
            "for a: `address` and `request` need a `kind`",
        ),
        (
            "callee = 'a'",
            "for a: the row says nothing: it needs `kind` or `gives`",
        ),
    ];
    errors("entry", &cases);
}

#[test]
fn the_error_for_a_client_row_says_what_is_wrong() {
    let start = "for a: the row has `address`, `request`, `document`, `topic`, or only `base`";
    let answer = "for a: `answer` is a place such as \"Return(0).<object#body>\"";
    let sends = "for a: `sends` is a place such as \"Return(0).<object#body>\"";
    let place = "is no place such as \"Arg(1).<object#body>\"";
    let cases = [
        ("address = 'Arg(0)'", "a client row needs `callee`"),
        ("callee = 'a'\nbody = 'Arg(0)'", start),
        (
            "callee = 'a'\naddress = 'Arg(0)'\nrequest = 'Arg(1)'",
            start,
        ),
        (
            "callee = 'a'\nbase = 'Arg(0)'\nvariables = 'Arg(1)'",
            "for a: `variables` belongs to a `document`",
        ),
        (
            "callee = 'a'\nbase = 'Arg(0)'\nsends = 'Return(0)'",
            "for a: `sends` belongs to a `document`",
        ),
        ("callee = 'a'\nbase = 'Arg(0)'\nanswer = 'Arg(0)'", answer),
        ("callee = 'a'\ndocument = 'Arg(0)'\nsends = 'Arg(0)'", sends),
        ("callee = 'a'\naddress = 'url'", place),
        ("callee = 'a'\naddress = 'Arg(0)'\nbase = 'Arg(0).x'", place),
        ("callee = 'a'\naddress = 'Arg(0)'\nname = 'x'", place),
        (
            "callee = 'a'\naddress = 'Arg(0)'\nhost = ['Arg(1)', 'x']",
            place,
        ),
        ("callee = 'a'\naddress = 'Arg(0)'\nbody = 'x'", place),
        ("callee = 'a'\naddress = 'Arg(0)'\nquery = 'x'", place),
        ("callee = 'a'\naddress = 'Arg(0)'\nheaders = 'x'", place),
        ("callee = 'a'\nrequest = 'x'", place),
        ("callee = 'a'\ndocument = 'x'", place),
        ("callee = 'a'\ndocument = 'Arg(0)'\nvariables = 'x'", place),
        (
            "callee = 'a'\naddress = 'Arg(0)'\nmethod = 'Arg(x)'",
            "for a: `method` is a word such as POST, or a place",
        ),
    ];
    errors("client", &cases);
}

#[test]
fn the_error_for_each_other_row_says_what_is_wrong() {
    let places = "is no place of a request (body, query, path, headers, args, value, key)";
    let parts = "the message row for a needs `parts` such as \"<object#body>\"";
    let cases = [
        ("type = 'a'\nparts = []", parts),
        ("type = 'a'\nparts = ['body']", parts),
        (
            "type = 'a'\nparts = ['<object#b>']\nplaces = { body = '<object#c>' }",
            "for a: `places` has \"<object#c>\", which is not in `parts`",
        ),
        (
            "type = 'a'\nparts = ['']\nplaces = { cookies = '' }",
            places,
        ),
    ];
    errors("message", &cases);
    let cases = [
        (
            "decorator = 'a'",
            "the parameter row for a needs `request = true` or `type`",
        ),
        ("decorator = 'a'\nrequest = true\nplace = 'cookies'", places),
    ];
    errors("parameter", &cases);
    let one = "an answer row has `type` or `callee`";
    let cases = [
        ("part = ''", one),
        ("type = 'a'\ncallee = 'b'\npart = ''", one),
        (
            "type = 'a'\npart = 'body'",
            "the answer row for a needs a `part` such as \"<object#body>\"",
        ),
    ];
    errors("answer", &cases);
    let router =
        "for a: `router` is a place such as \"Arg(2)\", \"Arg(1).Parameter(0)\" or \"Return(0)\"";
    let cases = [
        ("callee = 'a'\nrouter = 'x'", router),
        ("callee = 'a'\nrouter = 'Return(1)'", router),
        ("callee = 'a'\nrouter = 'Arg(0).Parameter(x)'", router),
        (
            "callee = 'a'\nrouter = 'Return(0)'\naddress = 'x'",
            "the mount row for a: x is no place",
        ),
    ];
    errors("mount", &cases);
}

#[test]
fn a_key_that_a_row_does_not_have_is_an_error() {
    let cases = [
        ("entry", "callee = 'a'\nkind = 'http'"),
        ("is", "name = 'a'\ntype = 'b'"),
        ("parameter", "decorator = 'a'\nrequest = true"),
        ("message", "type = 'a'\nparts = ['']"),
        ("client", "callee = 'a'\naddress = 'Arg(0)'"),
        ("answer", "type = 'a'"),
        ("mount", "callee = 'a'\nrouter = 'Arg(0)'"),
    ];
    for (kind, lines) in cases {
        let row = format!("[[{kind}]]\n{lines}\n");
        rows(&row);
        let e = error(&(row + "other = 1"));
        assert!(e.contains("unknown field `other`"), "{e}");
    }
}
