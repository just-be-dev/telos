"""What Blood's diagnostics say beyond Rust's (differences/messages.md), left out of a comparison."""
import json

UNLISTED = ", which its signature doesn't list"
# Where a requirement error is: Rust names the declaration, Blood the call in it.
PLACE = ("message", "span", "line", "col", "range", "origin", "rendered", "loc")


def same(ours, theirs):
    """Whether two JSON values differ only by related places, help, and the place and words of requirement errors."""
    if isinstance(ours, dict) and isinstance(theirs, dict):
        added = {"related", "help", "relatedInformation"} & (ours.keys() - theirs.keys())
        ours, theirs = ({k: v for k, v in x.items() if k not in added} for x in (ours, theirs))
        if ours.get("code") == theirs.get("code") and isinstance(ours.get("message"), str):
            ours["message"] = ours["message"].split("\nhelp: ")[0]
            unlisted = ours["message"].endswith(UNLISTED)
            if ours["code"] == "requirements" and (unlisted or ours["message"].endswith(" outside its declared requirements")):
                # A guard keeps Rust's words.
                drop = {*PLACE} if unlisted else {*PLACE} - {"message"}
                ours, theirs = ({k: v for k, v in x.items() if k not in drop} for x in (ours, theirs))
        return ours.keys() == theirs.keys() and all(same(ours[k], theirs[k]) for k in ours)
    if isinstance(ours, list) and isinstance(theirs, list):
        return len(ours) == len(theirs) and all(map(same, ours, theirs))
    return ours == theirs


def same_text(ours, theirs):
    """`same` for two texts, each JSON or not."""
    if ours == theirs: return True
    try: return same(json.loads(ours), json.loads(theirs))
    except ValueError: return False
