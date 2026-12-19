"""KeptDB: an embedded memory store that knows what is still true.

    from keptdb import Memory

    memory = Memory("memory.db")
    memory.store(subject="Asha", attribute="lives_in", value="Kochi",
                 cardinality="one", definition="the city a person lives in",
                 valid_from="2024-01-10", trust="user", source="chat")
    memory.store(subject="Asha", attribute="lives_in", value="Pune",
                 valid_from="2025-06-01", trust="user", source="chat")
    memory.fact("Asha", "lives_in")["values"]      # ['Pune']

Every method returns a dict. Lookups carry a "status": "found",
"not_recorded", "conflicting", or for search "weak_match". A request the
store refuses (a missing argument, an unknown attribute) raises ValueError
with a message that says what to do.
"""

import json

from ._keptdb import Native, __version__

__all__ = ["Memory", "__version__"]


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

    def _call(self, tool, **arguments):
        given = {k: v for k, v in arguments.items() if v is not None}
        return json.loads(self._native.call(tool, json.dumps(given)))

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
