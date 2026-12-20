//! Compare elaborated declaration counts for two ways to forward member calls.
//! Run with `cargo run -p telos --example member_sharing`.
use telos_check::{LoadPolicy, load};
use telos_core::Source;

fn program(n: usize, shared: bool) -> Source {
    let mut text = String::from(
        r#"
effect Show<T> = | show(x:T) -> String
impl Show<Int> { show(x) => "{x}" }
impl Show<String> { show(x) => x }
impl special() for Show<Int> { show(x) => "overridden" }
fn display<T>(x:T) -> String { match x { [k](p) => Show.show(p) } }
"#,
    );
    text.push_str(if shared {
        "fn pair(f,g,a,b) { (f(a),g(b)) }\n"
    } else {
        "fn pair<A,B>(a:A,b:B) { (display(a),display(b)) }\n"
    });
    for i in 0..n {
        text.push_str(&format!("type F{i} = | C{i}(Int) | D{i}(String)\n"));
    }
    let extra = if shared { "display, display, " } else { "" };
    let mut calls = vec![];
    for i in 0..n {
        for j in 0..n {
            let given = if (i + j) % 2 == 0 { " given special()" } else { "" };
            calls.push(format!("pair({extra}C{i}({i}), D{j}(\"{j}\")){given}"));
        }
    }
    text.push_str(&format!("fn main() requires {{}} {{ [{}] }}\n", calls.join(", ")));
    Source::new("sharing.telos", text).expect("generated program fits")
}

fn main() {
    println!("families shared display_bodies pair_bodies");
    for n in [1, 2, 4, 8] {
        let mut baseline = None;
        for shared in [false, true] {
            let src = program(n, shared);
            let checked = load(&src, LoadPolicy::RequireVerified).expect("checks");
            let count = |name: &str| {
                let marker = format!(":{name}:");
                checked
                    .program()
                    .decls
                    .iter()
                    .filter(|d| {
                        let id = d.name().as_str();
                        id == name || (id.starts_with("#members:") && id.contains(&marker))
                    })
                    .count()
            };
            let result =
                telos::load(&src).expect("loads").call("main", &[]).expect("runs").to_string();
            if let Some(before) = &baseline {
                assert_eq!(before, &result, "different results for {n} families");
            } else {
                baseline = Some(result);
            }
            println!("{n} {shared} {} {}", count("display"), count("pair"));
        }
    }
}
