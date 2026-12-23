"""Token mutations of Telos programs, shared by the differential tests of the checker."""
import re

TOKEN = re.compile(r'\s+|//[^\n]*|"(?:[^"\\]|\\.)*"|[A-Za-z_]\w*|\d+|->|=>|==|!=|<=|>=|&&|\|\||\|>|<\||\?\?|\?\.|\.\.|.', re.S)
EXTRA = "Int String Bool Never Unit () 0 1 \"s\" true false _ None Some Ok Err x n ? ! * mut let match loop break return requires {} (1,2) {a:1} [1] 1.5 ?? List Result Option Range == + && < .. if".split()

WORDS = "fn let mut match given for in while loop break continue return error effect impl machine type requires as if caused_by initial state".split()
OPS = "+ - * / % == != < <= > >= && ||".split()
CLASS = {
    "word": WORDS, "type": "Int String Bool Never Unit Float List Option Result Range Some None Ok Err".split(),
    "name": "x n f List _ true false None".split(), "literal": '0 1 7 "s" "" 1.5 true () None'.split(),
}


def kind(t):
    if not t or t in WORDS: return "word" if t else "punct"
    if t[0] == '"' or t[0].isdigit(): return "literal"
    if t[0].isupper(): return "type"
    if t[0].isalpha() or t[0] == "_": return "name"
    return "punct"


def mutate(rng, text, edits=3, words=False):
    """`text` with one to `edits` token edits (`words`: only of names, types, literals and operators,
    each by one of its kind, so most results parse), or None when it has no tokens."""
    toks = TOKEN.findall(text)
    solid = [k for k, t in enumerate(toks) if t.strip() and not t.startswith("//")]
    if not solid: return None
    for _ in range(rng.randint(1, edits)):
        k = rng.choice(solid)
        if k >= len(toks): continue
        op = rng.random() * (0.8 if words else 1)
        if words and kind(toks[k]) == "punct" and toks[k] not in OPS: continue
        same = [j for j in solid if j < len(toks) and kind(toks[j]) == kind(toks[k])]
        if op < 0.8 and kind(toks[k]) != "punct":
            toks[k] = toks[rng.choice(same)] if rng.random() < 0.7 else rng.choice(CLASS[kind(toks[k])])
        elif op < 0.8 and toks[k] in OPS: toks[k] = rng.choice(OPS)
        elif op < 0.45: toks[k] = toks[min(rng.choice(solid), len(toks) - 1)]
        elif op < 0.65: toks[k] = rng.choice(EXTRA)
        elif op < 0.8: toks[k] = ""
        elif op < 0.9: toks[k] = toks[k] + " " + toks[k]
        else:
            j = min(rng.choice(solid), len(toks) - 1)
            toks[k], toks[j] = toks[j], toks[k]
    return "".join(toks)


RETURN = re.compile(r"->\s*([^\n{=]+?)(?=\s*(?:requires\b|\{|\n))")


def completion_edit(rng, text):
    """An edit aimed at completion (§8.3.2): another return type, or another shape for a value."""
    errors = re.findall(r"\berror (\w+)", text) or ["Never"]
    returns = list(RETURN.finditer(text))
    if returns and rng.random() < 0.4:
        m = rng.choice(returns)
        t = m.group(1).strip()
        new = rng.choice([f"-> Option<{t}>", f"-> Result<{t}, {rng.choice(errors)}>", f"-> Result<Option<{t}>, {rng.choice(errors)}>", "", "-> Unit", "-> " + t.rstrip("?"), "-> _"])
        return text[: m.start()] + new + text[m.end() :]
    values = [m for m in TOKEN.finditer(text) if kind(m.group()) in ("name", "literal", "type") and m.group().strip()]
    if not values: return text
    m = rng.choice(values)
    v = m.group()
    new = rng.choice(["Some({})", "Ok({})", "None", "{{ {} }}", "return {}", "if true {{ {} }} else {{ {} }}", "{}?", "{}!", "match 1 {{ _ => {} }}", "match 1 {{ 1 => {}, _ => None }}", "()", "{} ?? {}", "Err(" + rng.choice(errors) + ")", "{{ {}! }}", "let _ = {}", "{}\n{}", "fn() {{ {} }}()", "try {{ {} }}", "loop {{ break {} }}"])
    return text[: m.start()] + new.replace("{}", v).replace("{{", "{").replace("}}", "}") + text[m.end() :]


def corpus(files):
    """The texts of `files` the mutations start from."""
    return [t for t in (open(f).read() for f in files) if len(t) < 6000 and "import" not in t]
