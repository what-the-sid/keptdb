"""KeptDB: an embedded memory store that knows what is still true.

    from keptdb import Memory

    memory = Memory("memory.db")

    memory.set("sam", "city", "Kochi", since="2024-01-10")
    memory.set("sam", "city", "Pune", since="2025-06-01")   # replaces Kochi
    memory.add("sam", "allergy", "peanuts")                  # adds to a list

    memory.get("sam", "city")                    # 'Pune'
    memory.get("sam", "city", at="2024-08-01")   # 'Kochi'
    memory.get("sam", "allergy")                 # ['peanuts']
    memory.get("sam", "employer")                # None

`set`, `add`, `remove`, `get` and `history` are the short way to work with
facts. The longer methods (`store`, `fact`, `timeline`, ...) are the same
tools an agent gets; they return dicts with a "status" and every detail.
A request the store refuses raises ValueError with a message that says what
to do.
"""

import json

from ._keptdb import Native, __version__

__all__ = ["Answer", "Memory", "__version__"]


class Answer(str):
    """The answer to `Memory.ask`: text, with the details as attributes."""

    def __new__(cls, reply, memory=None, before=None):
        answer = super().__new__(cls, reply["answer"])
        answer._memory = memory
        # What a follow-up question is about: this answer's subject and
        # attribute, or the ones before it when this answer found none.
        answer._about = {"subject": reply["subject"] or (before or {}).get("subject"),
                         "attribute": reply["attribute"] or (before or {}).get("attribute")}
        answer.status = reply["status"]
        answer.yes = reply["yes"]
        answer.values = reply["values"]
        answer.subject = reply["subject"]
        answer.attribute = reply["attribute"]
        answer.via = reply["via"]
        answer.facts = reply["facts"]
        answer.held = reply["held"]
        answer.passages = reply["passages"]
        answer.also_ask = reply.get("also_ask", [])
        return answer

    def suggest(self, limit=5):
        """Other questions the store can answer about the same subject.

            answer = memory.ask("What is Maya's diet?")
            answer.suggest()      # ["What are Maya's allergies?", "What is Maya's city?"]
        """
        if not self.subject:
            return []
        return self._memory.suggest(self.subject, limit=limit, after=self)

    def ask(self, question, *, now=None):
        """A follow-up question, keeping the context of this answer.

            answer = memory.ask("What is Maya's diet?")
            answer.ask("and in February?")          # still Maya, still diet
            answer.ask("what about her allergies?") # still Maya

        A follow-up that names another subject or another thing moves on to
        it, and later follow-ups continue from there.
        """
        return self._memory.ask(question, now=now, after=self)


class Memory:
    """One memory file.

    path:  the database file; created if it does not exist.
    model: a Model2Vec embedding model for search by meaning, as a Hugging
           Face repository name (for example "minishlab/potion-base-8M") or a
           local folder. It is downloaded on first use. Without one, search
           matches words and spelling only.

    Use a Memory from the thread that created it. Several processes or
    threads may each open the same file; their writes queue.
    """

    def __init__(self, path, model=None):
        self._native = Native(str(path), model)
        self._kinds = {}

    def _call(self, tool, **arguments):
        given = {k: v for k, v in arguments.items() if v is not None}
        return json.loads(self._native.call(tool, json.dumps(given)))

    # ---- the short way ----

    def _many(self, attribute):
        """True if the attribute holds several values, False if one, None if unknown."""
        if attribute not in self._kinds:
            self._kinds = {a["attribute"]: a["cardinality"] == "many" for a in self._call("fact")["catalogue"]}
        return self._kinds.get(attribute)

    def _ensure(self, attribute, many):
        known = self._many(attribute)
        if known is None:
            self.define(attribute, many=many)
        elif known != many:
            raise ValueError(
                f"'{attribute}' holds several values at once: use add() and remove()" if known
                else f"'{attribute}' holds one value at a time: use set()")

    def define(self, attribute, description="", *, many=False):
        """Describe an attribute before using it. Optional: `set` and `add`
        define an attribute the first time they see it.

        many=False: a subject has one value at a time (a city, a plan); a new
        value replaces the old one. many=True: values add up (allergies,
        languages). The description helps an agent pick the right attribute.
        """
        self._call("define", attribute=attribute, many=many, definition=description)
        self._kinds[attribute] = many

    def set(self, subject, attribute, value, *, since=None, source=None, trust="user", read_from=None):
        """Record the value of something that has one value at a time.

        A newer value replaces the older one, which stays in the history.
        since: when it became true, a date like "2026-03-14"; default now.
        trust: "user", "document", "tool", "web" or "agent". A less trusted
        source cannot replace a more trusted one; its claim is held instead.
        Returns the recorded fact; fact["held"] is True if it was not believed.

        read_from: for a value that a file states, such as a port in a config
        file: the file's path, or (path, pattern) where the pattern's first
        group captures the value. The fact is then read from the file again
        before every answer, so it follows the file:

            memory.set("orion", "api_port", 8080, read_from="src/config.ts")
            # ... someone edits the file to say 9090 ...
            memory.get("orion", "api_port")     # '9090'

        With only a path, the pattern is worked out from the value, which
        must appear exactly once in the file.
        """
        self._ensure(attribute, many=False)
        if isinstance(read_from, (tuple, list)):
            read_from = {"file": read_from[0], "pattern": read_from[1]}
        return self._call("store", subject=subject, attribute=attribute, value=str(value),
                          valid_from=since, source=source, trust=trust, read_from=read_from)["fact"]

    def probes(self):
        """Facts that are read from files: subject, attribute, file, pattern,
        and could_not_check when the file is gone or no longer matches."""
        return self._call("probes")

    def add(self, subject, attribute, value, *, since=None, source=None, trust="user"):
        """Add a value to something that holds several, such as allergies."""
        self._ensure(attribute, many=True)
        return self._call("store", subject=subject, attribute=attribute, value=str(value),
                          valid_from=since, source=source, trust=trust)["fact"]

    def remove(self, subject, attribute, value, *, since=None):
        """Say a value stopped being true. It stays in the history."""
        return self._call("retract", subject=subject, attribute=attribute, value=str(value), at=since)["ended"] > 0

    def get(self, subject, attribute, *, at=None):
        """What is true now, or was true on a date.

        One value at a time: the value, or None if nothing is recorded.
        Several values: a list, empty if nothing is recorded.
        Use `fact` to also see the source, the dispute status and the reason.
        """
        many = self._many(attribute)
        if many is None:
            return None
        if at is None:
            values = self._call("fact", subject=subject, attribute=attribute)["values"]
        else:
            values = self._call("timeline", subject=subject, attribute=attribute, at=at).get("values", [])
        return values if many else (values[0] if values else None)

    def history(self, subject, attribute):
        """Every value recorded, oldest first, as dicts with value, since,
        until (None while still true), source and trust."""
        if self._many(attribute) is None:
            return []
        facts = self._call("timeline", subject=subject, attribute=attribute).get("history", [])
        return [{"value": f["value"], "since": f["valid_from"], "until": f["valid_to"],
                 "source": f["source"], "trust": f["trust"]} for f in facts if not f["held"]]

    def ask(self, question, *, now=None, means=None, after=None):
        """Answer a question in plain words from what is stored.

            memory.ask("is maya vegan now?")
            # 'Yes. Maya's diet is vegan, since 2026-03-02 (Maya, in chat).'

        The result is the answer as text, and also carries: status ("found",
        "not_recorded", "conflicting", "weak_match", "unclear"), yes (True,
        False or None), values, subject, attribute, facts and passages.

        No language model is used. It handles a direct question about one
        subject and one thing about it, with an optional date ("in February",
        "on 2026-02-15", "last year"). When it cannot tell what is asked it
        says so instead of guessing. now: a date to treat as today.

        means: the attribute this question is about. It teaches the wording,
        as `teach` does, and then answers.

        after: an earlier answer, to ask a follow-up in its context. The
        usual way to write that is `answer.ask("and in February?")`.
        """
        before = getattr(after, "_about", None)
        if before is not None and not before.get("subject"):
            before = None
        return Answer(self._call("ask", question=question, now=now, means=means, after=before), self, before)

    def teach(self, wording, attribute, *, source=None):
        """Teach `ask` a wording: memory.teach("boss", "manager").

        After this, "Who is Arjun's boss?" is answered from the attribute
        `manager`, for every subject. `wording` can be a few words or a whole
        question; the subject, the date and small words are dropped. Returns
        the phrase that was learned. It is an ordinary record: `wordings()`
        lists them and `unteach` removes one.
        """
        return self._call("teach", wording=wording, attribute=attribute, source=source)["learned"]

    def unteach(self, wording):
        """Forget a taught wording. Returns whether it was known."""
        return self._call("unteach", wording=wording)["forgotten"]

    def context(self, request, *, max_chars=1600, now=None):
        """What is stored that bears on a request, as text for a prompt.

        For a request that is not a lookup, such as "Help me find recipes
        for Maya". KeptDB does not write the reply: your language model
        does. This returns what it should be told first, everything
        currently believed about the subject the request names, then the
        notes that fit:

            facts = memory.context("Help me find recipes for Maya")
            # Known about Maya:
            # - diet: vegan
            # - allergy: peanuts
            # Notes:
            # - Note maya/notes: Maya cooks for four people on Sundays ...
            reply = your_model(facts + "\n\nUser: Help me find recipes for Maya")

        Returns "" when nothing is known. No model is needed for this call.
        """
        return self._call("context", message=request, max_chars=max_chars, now=now)

    def suggest(self, about="", *, limit=5, after=None):
        """Questions the store can answer, newest facts first.

            memory.suggest()                # ["What is Maya's diet?", ...]
            memory.suggest("what is may")   # narrowed as someone types

        about: a subject, or the words typed so far. Each suggestion is
        checked with ask before it is offered, so none comes back
        "not recorded". after: an answer, to leave out what it just answered.
        """
        skip = None
        if after is not None and getattr(after, "subject", None) and getattr(after, "attribute", None):
            skip = {"subject": after.subject, "attribute": after.attribute}
        return self._call("suggest", about=about, limit=limit, after=skip)

    def wordings(self):
        """Every taught wording, as {wording: attribute}."""
        return {w["wording"]: w["attribute"] for w in self._call("wordings")}

    def why(self, subject, attribute):
        """In plain words: what is believed, since when, on whose word, and
        which claims were not believed. Returns text, one line per value."""
        if self._many(attribute) is None:
            return "nothing recorded"
        answer = self._call("fact", subject=subject, attribute=attribute)
        lines = [f"{f['value']}: since {f['valid_from']}, from {f['trust']} ({f['source'] or 'no source given'})"
                 for f in answer.get("facts", [])]
        lines += [f"not believed: {d['value']}, from {d['trust']} ({d['source'] or 'no source given'}): "
                  + d["rule"].replace("held: ", "") for d in answer.get("disputed_by", [])]
        return "\n".join(lines) or "nothing recorded"

    def save(self, name, text, *, files=None, source=None, trust="document"):
        """Store a document, or a new version of it. Returns its version number.

        files: for a note about code, the files it describes, as paths inside
        the folder the program runs in. Paths written in the text are linked
        by themselves. When a linked file later changes or is removed, the
        note is listed by `stale()` until it is saved again or confirmed.
        """
        return self._call("store", name=name, text=text, files=files, source=source, trust=trust)["version"]

    def save_file(self, path, name=None, *, source=None, trust="document"):
        """Store a PDF or a plain text file as a document. Returns its version number.

        A PDF is read page by page, and `search` results from it carry the
        page number. Only text that is in the file is read: a scanned page is
        a picture and has none; if no page has text, this raises an error.
        name: the document's name; the file's own name when left out.
        Storing the same file again adds a version only if its text changed.
        """
        return self._call("store", file=str(path), name=name, source=source, trust=trust)["version"]

    def stale(self):
        """Notes that may be out of date, as {name: ["src/export.ts changed", ...]}."""
        return {n["name"]: n["because"] for n in self._call("stale")}

    def confirm(self, name):
        """Say a note still holds: record its linked files as they are now."""
        return self._call("confirm", name=name)["linked_files"]

    def find(self, query, *, limit=5):
        """The passages that best match a question, best first, as text."""
        return [r["text"] for r in self._call("search", query=query, limit=limit).get("results", [])]

    # ---- the full tools, as an agent sees them ----

    def store(self, *, name=None, text=None, subject=None, attribute=None, value=None,
              valid_from=None, cardinality=None, definition=None, new_attribute=None,
              source=None, trust=None):
        """Save a document (name, text) or a fact (subject, attribute, value).

        Storing a name again adds a version. A new attribute needs
        cardinality ("one" or "many") and is refused if it looks like an
        existing one, unless new_attribute=True. valid_from is a date such as
        "2026-03-14" or milliseconds since 1970. trust is "user", "document",
        "tool", "web" or "agent" (the default).
        """
        return self._call("store", name=name, text=text, subject=subject, attribute=attribute,
                          value=value, valid_from=valid_from, cardinality=cardinality,
                          definition=definition, new_attribute=new_attribute, source=source, trust=trust)

    def search(self, query, *, limit=None, mode=None, max_tokens=None):
        """Find passages by keywords or meaning.

        status is "found", "weak_match" (leads, not answers) or
        "not_recorded". mode is "auto", "keyword", "semantic" or "hybrid".
        """
        return self._call("search", query=query, limit=limit, mode=mode, max_tokens=max_tokens)

    def grep(self, text, *, limit=None):
        """Find passages containing an exact piece of text, ignoring case."""
        return self._call("grep", text=text, limit=limit)

    def read(self, name, *, version=None, max_tokens=None):
        """Return a document in full, or one earlier version of it."""
        return self._call("read", name=name, version=version, max_tokens=max_tokens)

    def fact(self, subject=None, attribute=None):
        """What is true now. status is "found", "not_recorded" or "conflicting".

        With no arguments, lists the attribute catalogue.
        """
        return self._call("fact", subject=subject, attribute=attribute)

    def timeline(self, subject, attribute, *, at=None, as_of_write=None):
        """Every value with the period it was true.

        at: only the value true at that time. as_of_write: what was believed
        after that write number.
        """
        return self._call("timeline", subject=subject, attribute=attribute, at=at, as_of_write=as_of_write)

    def resolve(self, held_id=None, accept=None):
        """List open disputes, or settle one: accept=True believes the held value."""
        return self._call("resolve", held_id=held_id, accept=accept)

    def undo(self, write=None):
        """List recent writes, or take one back by its number."""
        return self._call("undo", write=write)

    def forget(self, *, name=None, subject=None):
        """Permanently remove a document or everything about a subject."""
        return self._call("forget", name=name, subject=subject)
