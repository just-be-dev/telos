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


def mutate(rng, text):
    """`text` with one to three token edits, or None when it has no tokens."""
    toks = TOKEN.findall(text)
    solid = [k for k, t in enumerate(toks) if t.strip() and not t.startswith("//")]
    if not solid: return None
    for _ in range(rng.randint(1, 3)):
        k = rng.choice(solid)
        if k >= len(toks): continue
        op = rng.random()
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


def corpus(files):
    """The texts of `files` the mutations start from."""
    return [t for t in (open(f).read() for f in files) if len(t) < 6000 and "import" not in t]
