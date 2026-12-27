//! Flow IR files made by hand, for tests without a frontend.

use flow::proto::{
    content::C, BodyState, Callee, Content, Dispatch, Endpoint, FactKind, FieldDef, FlowFunction,
    FlowPackage, Manifest, MessagePart, Node, NodeKind, Op, Site, Step, TypeClass,
};
use prost::Message;
use std::path::Path;

/// One file with functions of a service.
pub struct Facts(FlowPackage);

/// A part of a request: (parameter, argument or result; fields to it; place; names from the place on).
pub type Part<'a> = (u32, &'a [&'a str], &'a str, &'a [&'a str]);

fn index(table: &mut Vec<String>, text: &str) -> u32 {
    let known = table.iter().position(|t| t == text);
    known.unwrap_or_else(|| {
        table.push(text.to_string());
        table.len() - 1
    }) as u32
}

impl Facts {
    pub fn new(frontend: &str) -> Facts {
        let facts = (1..=15).chain([32]).collect();
        assert_eq!(FactKind::FactRequests as i32, 32);
        Facts(FlowPackage {
            manifest: Some(Manifest {
                language: None,
                schema_version: 1,
                frontend: frontend.into(),
                frontend_version: "test".into(),
                facts,
            }),
            package: "src".into(),
            types: vec![String::new()],
            consts: vec![String::new()],
            strings: vec![String::new()],
            callees: vec![Callee::default()],
            ..FlowPackage::default()
        })
    }

    /// The number of a text in the table of the file.
    pub fn text(&mut self, text: &str) -> u32 {
        index(&mut self.0.strings, text)
    }

    /// A field: `body` of an object, or `a.User#Name` of a struct.
    fn field(&mut self, name: &str) -> Content {
        let (owner, name) = name.split_once('#').unwrap_or(("object", name));
        let owner = index(&mut self.0.types, owner);
        let fields = &mut self.0.fields;
        let known = fields
            .iter()
            .position(|f| f.owner_type == owner && f.name == name);
        let at = known.unwrap_or_else(|| {
            fields.push(FieldDef {
                owner_type: owner,
                name: name.into(),
                ..FieldDef::default()
            });
            fields.len() - 1
        });
        Content {
            c: Some(C::Field(at as u32)),
        }
    }

    /// States the name on the wire and the type of a field.
    pub fn wire(&mut self, field: &str, wire: &str, ty: &str) {
        let Some(C::Field(at)) = self.field(field).c else {
            unreachable!()
        };
        self.0.fields[at as usize].wire = wire.into();
        self.0.fields[at as usize].r#type = index(&mut self.0.types, ty);
    }

    pub fn part(&mut self, (param, path, place, names): Part) -> MessagePart {
        MessagePart {
            param,
            path: path.iter().map(|field| self.field(field)).collect(),
            place: self.text(place),
            names: names.iter().map(|name| self.text(name)).collect(),
            ..MessagePart::default()
        }
    }

    pub fn owned(&mut self, ty: &str, part: Part) -> MessagePart {
        MessagePart {
            r#type: index(&mut self.0.types, ty),
            ..self.part(part)
        }
    }

    /// Adds a function in line `line` of its file. The name begins with the file: `src/a.ts:save`.
    pub fn function(&mut self, name: &str, line: u32, params: u32) -> Function<'_> {
        let file = name.split(':').next().unwrap_or("").to_string();
        let mut function = FlowFunction {
            iid: format!("{name}:{line}"),
            body: BodyState::BodyAnalysed as i32,
            symbol: self.text(name),
            file: self.text(&file),
            line,
            ..FlowFunction::default()
        };
        function.nodes = (0..params)
            .map(|i| Node {
                kind: NodeKind::NodeParam as i32,
                index: i,
                type_class: TypeClass::TypeInterface as i32,
                line,
                ..Node::default()
            })
            .collect();
        Function {
            facts: self,
            function,
        }
    }

    pub fn write(&self, folder: &Path) {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("src.pb"), self.0.encode_to_vec()).unwrap();
    }
}

pub struct Function<'f> {
    pub facts: &'f mut Facts,
    function: FlowFunction,
}

impl Function<'_> {
    fn node(&mut self, class: TypeClass, line: u32) -> u32 {
        self.function.nodes.push(Node {
            type_class: class as i32,
            line,
            ..Node::default()
        });
        self.function.nodes.len() as u32 - 1
    }

    fn step(&mut self, from: u32, to: u32, op: Op, content: Option<Content>) {
        self.function.steps.push(Step {
            from,
            to,
            op: op as i32,
            content,
            ..Step::default()
        });
    }

    /// The value in this field of a value.
    pub fn load(&mut self, from: u32, fields: &[&str]) -> u32 {
        let mut at = from;
        for field in fields {
            let to = self.node(TypeClass::TypeInterface, self.function.line);
            let content = self.facts.field(field);
            self.step(at, to, Op::Load, Some(content));
            at = to;
        }
        at
    }

    /// A new object with these values.
    pub fn object(&mut self, values: &[(&str, u32)]) -> u32 {
        let to = self.node(TypeClass::TypeStructPointer, self.function.line);
        for (field, value) in values {
            let content = self.facts.field(field);
            self.step(*value, to, Op::Store, Some(content));
        }
        to
    }

    /// Writes a value into a field of a value.
    pub fn put(&mut self, object: u32, field: &str, value: u32) {
        let content = self.facts.field(field);
        self.step(value, object, Op::Store, Some(content));
    }

    /// Calls a library function in this line. Gives the result.
    pub fn call(&mut self, callee: &str, line: u32, args: &[u32]) -> u32 {
        let result = self.node(TypeClass::TypeInterface, line);
        let site = self.function.sites.len() as u32;
        let node = &mut self.function.nodes[result as usize];
        node.kind = NodeKind::NodeResult as i32;
        node.site = site;
        let symbol = self.facts.text(callee);
        let targets = &mut self.facts.0.callees;
        targets.push(Callee {
            symbol,
            ..Callee::default()
        });
        self.function.sites.push(Site {
            cgf_site: site,
            dispatch: Dispatch::Static as i32,
            args: args.to_vec(),
            results: vec![result],
            line,
            callee: symbol,
            targets: vec![targets.len() as u32 - 1],
            ..Site::default()
        });
        result
    }

    /// The last call sends a request with these parts.
    pub fn sends(&mut self, contract: &str, parts: Vec<MessagePart>) {
        let rpc = self.facts.text(contract);
        let site = self.function.sites.last_mut().unwrap();
        (site.rpc, site.request) = (rpc, parts);
    }

    /// The code says the host of the request that the last call sends.
    pub fn host(&mut self, host: &str) {
        let host = self.facts.text(host);
        self.function.sites.last_mut().unwrap().host = host;
    }

    /// The last call gets an answer with these parts.
    pub fn gets(&mut self, parts: Vec<MessagePart>) {
        self.function.sites.last_mut().unwrap().response = parts;
    }

    /// The function gives this value back.
    pub fn gives(&mut self, value: u32) {
        let to = self.node(TypeClass::TypeInterface, self.function.line);
        self.function.nodes[to as usize].kind = NodeKind::NodeReturn as i32;
        self.step(value, to, Op::Copy, None);
    }

    /// Callers from outside enter here, with these parts of the request.
    pub fn entry(&mut self, kind: &str, contract: &str, params: &[u32], parts: Vec<MessagePart>) {
        let (kind, contract) = (self.facts.text(kind), self.facts.text(contract));
        self.function.endpoints.push(Endpoint {
            kind,
            contract,
            params: params.to_vec(),
            requests: parts,
            ..Endpoint::default()
        });
    }

    /// The last entry writes its answer into this part of a parameter.
    pub fn answers(&mut self, part: MessagePart) {
        self.function.endpoints.last_mut().unwrap().answer = Some(part);
    }

    pub fn end(self) {
        self.facts.0.functions.push(self.function);
    }
}
