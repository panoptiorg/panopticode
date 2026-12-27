//! The names of the starts and functions of TypeScript code, as people write them.
//!
//! A function has the path of its file in its name: `src/cart.ts:Cart.add`. Most handlers of a web framework are
//! functions without a name: the frontend calls them `src/server.ts:$1`, `src/server.ts:$2`, in the order of the file.
//! A person knows such a function by its address, `POST /cart`, and the number changes with each function above it.

use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

/// The file and the name of a TypeScript function. No name of a Go function has a `:`.
pub fn in_file(function: &str) -> Option<(&str, &str)> {
    function.rsplit_once(':')
}

/// Is it a function without a name, that no named function has around it?
pub fn is_nameless(function: &str) -> bool {
    in_file(function).is_some_and(|(_, name)| without_numbers(name).is_empty())
}

/// The name of a function, without the numbers that the frontend gives to functions inside of it and to functions with
/// the same name. Empty for a function without a name. `$store` and `Cart.#total` are names that people write.
pub fn without_numbers(name: &str) -> &str {
    let mut marks = name.match_indices(['$', '#']);
    let is_number = |at: usize| name[at + 1..].starts_with(|c: char| c.is_ascii_digit());
    let end = marks.find(|(at, _)| is_number(*at));
    end.map_or(name, |(at, _)| &name[..at])
}

/// The frontend reads a component of Svelte or Vue as one function with the name of the component, and its functions
/// are inside of it: `Card.save`. The source code has only `save`.
pub fn inside_of_component<'n>(file: &str, name: &'n str) -> &'n str {
    if file.ends_with(".svelte") || file.ends_with(".vue") {
        return name.split_once('.').map_or("", |(_, name)| name);
    }
    name
}

/// What a caller uses to reach a function, in words: `GET /users/{}`, `page /blog`. `contract`: the key of the contract,
/// like `http:GET /users/{}`. `None`: the key is no name for people.
pub fn address(contract: &str) -> Option<String> {
    let (kind, rest) = contract.split_once(':')?;
    let is_word = !kind.is_empty() && kind.bytes().all(|b| b.is_ascii_lowercase());
    if !is_word || rest.is_empty() {
        return None;
    }
    Some(match kind {
        "http" => rest.trim().to_string(),
        kind => format!("{kind} {rest}"),
    })
}

/// Does a person mean this address with `wanted`? `GET /users/:id`, `/users/[id]` and `/users/{}` are the same.
/// The name of a message is enough too: `mail` for `message mail`.
pub fn is_address(wanted: &str, address: &str) -> bool {
    if !address.contains('/') {
        let name = address.split_once(' ').map_or(address, |(_, name)| name);
        return !wanted.is_empty() && (wanted == address || wanted == name);
    }
    let (wanted, address) = (parts(wanted), parts(address));
    let same_method = wanted.0.is_empty() || wanted.0.eq_ignore_ascii_case(address.0);
    wanted.1.is_some() && wanted.1 == address.1 && same_method
}

/// The word before the path, and the path with `{}` in place of each parameter.
fn parts(address: &str) -> (&str, Option<String>) {
    let Some(at) = address.find('/') else {
        return (address, None);
    };
    let is_parameter = |part: &str| part.starts_with([':', '[', '{', '*', '$']);
    let path = address[at..].trim().trim_matches('/').split('/');
    let path = path.map(|part| if is_parameter(part) { "{}" } else { part });
    let path = path.collect::<Vec<_>>().join("/").to_lowercase();
    (address[..at].trim(), Some(path))
}

/// Does a person mean this function with `wanted`: the end of the path of its file, and its name or the last part of it?
/// `users.ts:create`, `src/users.ts:Users.create`.
pub fn is_in_file(wanted: &str, function: &str) -> bool {
    let (Some((file, name)), Some((path, full))) = (in_file(wanted), in_file(function)) else {
        return false;
    };
    let file = file.trim_start_matches("./").to_lowercase();
    let path = path.to_lowercase();
    let before = path.strip_suffix(&file);
    let same_file = before.is_some_and(|before| before.is_empty() || before.ends_with(['/', '.']));
    let last = full.rsplit('.').next().unwrap_or(full);
    let same_name = [full, last, without_numbers(full)]
        .iter()
        .any(|n| !n.is_empty() && n.eq_ignore_ascii_case(name));
    !file.is_empty() && same_file && same_name
}

/// A step of the engine in words, when the facts about TypeScript have a form of their own for it.
pub fn step_in_words(text: &str) -> Option<String> {
    if text.starts_with("capture load ") {
        return Some("the function uses a variable of the code around it".into());
    }
    if text.starts_with("call of a function value") {
        return Some("calls a function value".into());
    }
    let (verb, place) = match text.split_once(' ')? {
        ("load", place) => ("reads", place),
        ("store", place) => ("writes", place),
        _ => return None,
    };
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    // a variable that a function inside of the code uses too is a cell of the memory
    if place == "^" {
        return Some(format!("{verb} a variable"));
    }
    if place.strip_prefix("cap").is_some_and(is_number) {
        return Some("a function inside uses the variable".into());
    }
    // all objects have the same owner for their fields
    if let Some(field) = place.strip_prefix("object.") {
        return Some(format!("{verb} {field}"));
    }
    let element = place.strip_prefix("{k")?.strip_suffix('}')?;
    is_number(element).then(|| format!("{verb} element {element} of a list"))
}

/// The text without the folders before the names of source files, also folders like `(app)` and `[id]`.
pub fn without_folders(text: &str) -> Cow<'_, str> {
    static FILE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:[\w.@()\[\]$+=~-]+/)+([\w.@()\[\]$+=~-]+\.(?:[cm]?[jt]sx?|svelte|vue):)")
            .unwrap()
    });
    FILE.replace_all(text, "$1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_in_words() {
        for (step, words) in [
            ("load object.body", Some("reads body")),
            ("store {k0}", Some("writes element 0 of a list")),
            ("load ^", Some("reads a variable")),
            ("store cap2", Some("a function inside uses the variable")),
            (
                "capture load cap0@src/a.ts:f of the function value",
                Some("the function uses a variable of the code around it"),
            ),
            ("store {kname}", None),
            ("load Location#search", None),
            ("model sink fetch", None),
        ] {
            assert_eq!(step_in_words(step).as_deref(), words, "{step}");
        }
        assert_eq!(
            without_folders("call src/(app)/[id]/+page.svelte:Page.open; call path.join"),
            "call +page.svelte:Page.open; call path.join"
        );
    }

    #[test]
    fn the_address_of_a_contract() {
        for (contract, words) in [
            ("http:GET /users/{}", Some("GET /users/{}")),
            ("http: /api/any", Some("/api/any")),
            ("page:/blog", Some("page /blog")),
            // Go
            ("7b5addd20f8aa101d9287096e8335438", None),
            ("/shop.v1.Orders/List", None),
            ("", None),
        ] {
            assert_eq!(address(contract).as_deref(), words, "{contract}");
        }
    }

    #[test]
    fn people_write_an_address_in_many_ways() {
        for wanted in [
            "GET /users/:id",
            "get /users/[id]/",
            "/users/{}",
            "/Users/$id",
        ] {
            assert!(is_address(wanted, "GET /users/{}"), "{wanted}");
        }
        for wanted in ["POST /users/:id", "/users", "users", "GET", ""] {
            assert!(!is_address(wanted, "GET /users/{}"), "{wanted}");
        }
        assert!(is_address("/", "page /"));
    }

    #[test]
    fn people_write_a_function_with_the_end_of_its_path() {
        let function = "src/users/users.controller.ts:UsersController.create";
        for wanted in [
            "src/users/users.controller.ts:UsersController.create",
            "users.controller.ts:create",
            "./src/users/users.controller.ts:create",
            "controller.ts:userscontroller.create",
        ] {
            assert!(is_in_file(wanted, function), "{wanted}");
        }
        for wanted in [
            "ontroller.ts:create",
            "users.ts:create",
            "create",
            ":create",
        ] {
            assert!(!is_in_file(wanted, function), "{wanted}");
        }
        assert!(!is_in_file("a.ts:x", "(*example.com/a.T).X"));
    }

    #[test]
    fn a_message_is_known_by_its_name() {
        for (wanted, same) in [
            ("mail", true),
            ("message mail", true),
            ("mai", false),
            ("", false),
        ] {
            assert_eq!(is_address(wanted, "message mail"), same, "{wanted}");
        }
    }

    #[test]
    fn a_function_of_a_component() {
        for (file, name, short) in [
            ("src/Card.svelte", "Card.save", "save"),
            ("src/Card.svelte", "Card", ""),
            ("src/cart.ts", "Cart.save", "Cart.save"),
        ] {
            assert_eq!(inside_of_component(file, name), short);
        }
    }

    #[test]
    fn a_function_without_a_name() {
        assert!(is_nameless("src/a.ts:$1"));
        assert!(is_nameless("src/a.ts:$2$1"));
        assert!(!is_nameless("src/a.ts:save$1"));
        assert!(!is_nameless("example.com/a.F$1"));
        assert_eq!(without_numbers("save$1$2"), "save");
        assert_eq!(without_numbers("load#2"), "load");
        assert_eq!(without_numbers("$1"), "");
        assert_eq!(without_numbers("$store"), "$store");
        assert_eq!(without_numbers("Cart.#total"), "Cart.#total");
    }
}
