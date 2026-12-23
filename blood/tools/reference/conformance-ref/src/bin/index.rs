//! The Rust reference for blood/conformance/index_dump.blood: same arguments, same output lines.
use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};
use telos_conformance::compare::show;
use telos_conformance::corpus::{self, CorpusError};
use telos_conformance::extensions::{Extensions, PendingProgram, Polarity};
use telos_conformance::format::CaseError;
use telos_conformance::host::{self, Hook, HostAdapter, Observed, ScenarioInput};
use telos_conformance::spec::{self, Displacement, Disposition, Overrides};
use telos_conformance::{Implementation, Settings};

struct Row {
    brief: bool,
    fields: Vec<String>,
}

fn hash(s: &str) -> String {
    let h = s.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("#{h}")
}

impl Row {
    fn put(&mut self, s: impl Into<String>) {
        let s = s.into();
        self.fields.push(if self.brief && s.len() > 60 { hash(&s) } else { s });
    }
}

fn words(s: &str) -> Vec<String> {
    s.split(' ').filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

fn error(e: &CorpusError) -> String {
    match e {
        CorpusError::Extensions { .. } => format!("refused\t{e}"),
        CorpusError::Spec { problems } if problems[0].starts_with("overrides.json: ") => format!("refused\t{e}"),
        CorpusError::Spec { problems } => format!("broken\t{}", problems.join("\t")),
        CorpusError::Case { error: CaseError::Invalid(_), .. } => format!("invalid\t{e}"),
        CorpusError::Case { .. } => format!("refused\t{e}"),
        CorpusError::Io { .. } | CorpusError::TooLarge { .. } => format!("failed\t{e}"),
    }
}

fn overrides(o: &Overrides) -> Value {
    let all: Vec<Value> = o
        .overrides
        .iter()
        .map(|o| {
            let mut v = json!({ "case": o.case, "basis": o.basis.as_str(), "cite": o.cite, "reason": o.reason });
            if let Some(x) = &o.load {
                v["load"] = json!(x);
            }
            if let Some(x) = &o.check {
                v["check"] = json!(x);
            }
            match &o.runs {
                Some(Disposition::RejectedAtLoad) => v["runs"] = json!("rejected-at-load"),
                Some(Disposition::Split(ids)) => v["runs"] = json!({ "split": ids }),
                None => {}
            }
            v
        })
        .collect();
    json!({ "format": spec::OVERRIDES_FORMAT, "overrides": all })
}

fn spec(core_dir: &str, spec_dir: &str, prefixes: &[String], brief: bool) -> String {
    let mut row = Row { brief, fields: Vec::new() };
    match std::fs::read_to_string(format!("{spec_dir}/overrides.json")) {
        Ok(text) => row.put(Overrides::from_json(&text).map_or("undecodable".to_owned(), |o| overrides(&o).to_string())),
        Err(_) => row.put("unreadable"),
    }
    match spec::open(Path::new(core_dir), Path::new(spec_dir)) {
        Err(e) => row.fields.push(error(&e)),
        Ok(all) => {
            let c = all.select(prefixes);
            row.put("ok");
            row.put(c.cases.iter().map(|x| format!("{} {}", x.id, show(&x.case))).collect::<Vec<_>>().join("\n"));
            let applied = c.applied.iter().map(|(id, a)| {
                let bases: Vec<_> = a.bases.iter().map(|b| b.as_str()).collect();
                format!("{id} {} {} {} {}", bases.join(","), a.cite.join(","), a.load, a.check)
            });
            row.put(applied.collect::<Vec<_>>().join("\n"));
            let displaced = c.displaced.iter().map(|d| {
                let to = match &d.to {
                    Displacement::Moved(ids) => ids.join(","),
                    Displacement::Rejected => "-".to_owned(),
                };
                format!("{} {} {} {} {to}", d.case, d.index, d.name, d.tier.as_str())
            });
            row.put(displaced.collect::<Vec<_>>().join("\n"));
            row.put(c.render_ledger(false));
            row.put(c.render_ledger(true));
            let (reports, _) = c.run(&mut Implementation::pending(), Settings::default());
            let items = reports.iter().flat_map(|r| r.items.iter().map(|i| format!("{} {} {}", r.id, i.subject, i.tier.as_str())));
            row.put(items.collect::<Vec<_>>().join("\n"));
        }
    }
    row.fields.join("\t")
}

fn pending(p: &PendingProgram) -> Value {
    json!({ "id": p.id, "needs": p.needs.as_str(), "gap": p.gap })
}

fn index(dir: &str, brief: bool) -> String {
    let x = match Extensions::open(Path::new(dir)) {
        Ok(x) => x,
        Err(e) => return error(&e),
    };
    let cases = match corpus::load(&x.cases_dir(), &[]) {
        Ok(cases) => cases,
        Err(e) => return error(&e),
    };
    let mut row = Row { brief, fields: Vec::new() };
    row.put("ok");
    let bullets = x.index.bullets.iter().map(|b| {
        let mut v = json!({ "id": b.id, "readme": b.readme, "spec": b.spec, "positive": b.positive, "negative": b.negative,
            "pending": b.pending.iter().map(pending).collect::<Vec<_>>() });
        if let Some(added) = &b.added {
            v["added"] = json!(added);
        }
        v
    });
    let r = &x.index.readme;
    let shown = json!({ "format": x.index.format, "readme": { "rev": r.rev, "path": r.path, "section": r.section },
        "provisional": x.index.provisional, "bullets": bullets.collect::<Vec<_>>() });
    row.put(shown.to_string());
    row.put(x.pending_files.join("\n"));
    row.put(x.features().collect::<Vec<_>>().join("\n"));
    let ids = cases.iter().map(|c| &c.id).chain(&x.pending_files);
    row.put(ids.map(|id| format!("{id} {}", x.feature_of(id).unwrap_or("-"))).collect::<Vec<_>>().join("\n"));
    row.put(host::unlisted(&x).join("\n"));
    row.fields.push("--".to_owned());
    row.fields.extend(x.validate(&cases));
    row.fields.extend(host::validate(&x));
    row.fields.join("\t")
}

fn select(dir: &str, polarity: &str, features: &[String]) -> String {
    let x = match Extensions::open(Path::new(dir)) {
        Ok(x) => x,
        Err(e) => return error(&e),
    };
    let polarity = match polarity {
        "both" => Polarity::Both,
        "positive" => Polarity::Positive,
        _ => Polarity::Negative,
    };
    match x.select(features, polarity) {
        Err(e) => e,
        Ok(s) => {
            let cases: Vec<_> = s.cases.into_iter().collect();
            let waiting: Vec<_> = s.pending.iter().map(|(f, p)| format!("{f} {}", pending(p))).collect();
            format!("{}\t{}", cases.join(" "), waiting.join("\t"))
        }
    }
}

struct MadeUp(u64);

impl HostAdapter for MadeUp {
    fn supports(&self, hook: Hook) -> bool {
        self.0 >> (hook as u64) & 1 == 1
    }

    fn run(&mut self, input: &ScenarioInput<'_>) -> Observed {
        let detail = format!("{} {} {}", input.program, input.scenario.id, input.source.len());
        match detail.len() % 3 {
            0 => Observed::fail(detail),
            1 => Observed::pending(detail),
            _ => Observed::pass(detail),
        }
    }
}

fn host(dir: &str, hooks: u64, filters: &[String]) -> String {
    let x = match Extensions::open(Path::new(dir)) {
        Ok(x) => x,
        Err(e) => return error(&e),
    };
    let programs: Vec<(String, String)> = x
        .index
        .bullets
        .iter()
        .flat_map(|b| b.pending.iter().map(|p| (b.id.clone(), p.id.clone())))
        .filter(|(_, p)| filters.is_empty() || filters.iter().any(|f| host::filter_selects_program(f, p)))
        .collect();
    let reports = host::run_checks(&x, &programs, filters, &mut MadeUp(hooks));
    // Through a `Value`, which sorts the keys.
    let mut out: Vec<String> = reports.iter().map(|r| json!(r).to_string()).collect();
    out.extend(programs.iter().map(|(_, p)| format!("{p} {}", host::program_state(p, &reports).as_str())));
    out.join("\t")
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let brief = args.last().is_some_and(|a| a == "--brief");
    if brief {
        args.pop();
    }
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    if args[0] == "--catalogue" {
        for c in host::catalogue() {
            for s in c.scenarios {
                let needs: Vec<_> = s.needs.iter().map(|h| h.as_str()).collect();
                writeln!(out, "{}\t{}\t{}\t{}\t{}", c.program, s.id, s.spec, s.expect, needs.join(" ")).expect("writes");
            }
        }
        return;
    }
    for line in std::fs::read_to_string(&args[1]).expect("list").lines() {
        let mut part: Vec<&str> = line.split('\t').collect();
        part.resize(3.max(part.len()), "");
        let shown = match args[0].as_str() {
            "--spec" => spec(part[0], part[1], &words(part[2]), brief),
            "--index" => index(part[0], brief),
            "--select" => select(part[0], part[1], &words(part[2])),
            _ => host(part[0], part[1].parse().unwrap_or(0), &words(part[2])),
        };
        writeln!(out, "{}", shown.replace('\n', "\\n")).expect("writes");
    }
}
