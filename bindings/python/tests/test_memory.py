"""Checks for the Python package. Run with: python tests/test_memory.py

Needs the package installed (see the README). No model is downloaded unless
KEPTDB_TEST_MODEL names one.
"""

import os
import tempfile

from keptdb import Memory, __version__


def check_facts(folder):
    memory = Memory(os.path.join(folder, "facts.db"))
    first = memory.store(subject="Asha", attribute="lives_in", value="Kochi", cardinality="one",
                         definition="the city a person lives in", valid_from="2024-01-10",
                         trust="user", source="chat, January")
    assert (first["stored"], first["outcome"]) == ("fact", "recorded"), first
    memory.store(subject="Asha", attribute="lives_in", value="Pune", valid_from="2025-06-01",
                 trust="user", source="chat, June")

    now = memory.fact("Asha", "lives_in")
    assert (now["status"], now["values"]) == ("found", ["Pune"]), now
    then = memory.timeline("Asha", "lives_in", at="2024-08-01")
    assert then["values"] == ["Kochi"], then
    assert memory.fact("Asha", "works_at")["status"] == "not_recorded"

    # A weaker source cannot replace what the user said.
    weaker = memory.store(subject="Asha", attribute="lives_in", value="Paris", valid_from="2026-01-01",
                          trust="web", source="a blog")
    assert weaker["fact"]["held"], weaker
    disputed = memory.fact("Asha", "lives_in")
    assert (disputed["status"], disputed["values"]) == ("conflicting", ["Pune"]), disputed
    open_disputes = memory.resolve()["open_disputes"]
    assert len(open_disputes) == 1, open_disputes
    memory.resolve(held_id=open_disputes[0]["held"]["id"], accept=False)
    assert memory.fact("Asha", "lives_in")["status"] == "found"

    # A write can be taken back.
    last = memory.undo()["recent_writes"][0]
    assert last["kind"] == "resolve" or last["write"] >= 3, last
    memory.undo(write=2)
    assert memory.fact("Asha", "lives_in")["values"] == ["Kochi"]

    # A refused request is a ValueError that says what is wrong.
    try:
        memory.store(subject="Asha", attribute="shoe_size", value="7")
    except ValueError as error:
        assert "cardinality" in str(error), error
    else:
        raise AssertionError("an unknown attribute was accepted")


def check_documents(folder):
    memory = Memory(os.path.join(folder, "documents.db"))
    memory.store(name="handbook", text="Office hours are 9 to 5.\n\nLunch is at noon.", source="test")
    second = memory.store(name="handbook", text="Office hours are 10 to 6.\n\nLunch is at noon.", source="test")
    assert second["version"] == 2, second
    assert "10 to 6" in memory.read("handbook")["text"]
    assert "9 to 5" in memory.read("handbook", version=1)["text"]
    found = memory.search("office hours")
    assert found["status"] == "found" and "10 to 6" in found["results"][0]["text"], found
    assert memory.grep("LUNCH")["results"], "grep ignores case"
    # Without a model, an unrelated question is at best a weak match.
    assert memory.search("quarterly revenue forecast")["status"] in ("weak_match", "not_recorded")

    # The file can be closed and opened again.
    del memory
    again = Memory(os.path.join(folder, "documents.db"))
    assert "10 to 6" in again.read("handbook")["text"]
    again.forget(name="handbook")
    assert again.grep("lunch")["status"] == "not_recorded"


def check_meaning(folder, model):
    memory = Memory(os.path.join(folder, "meaning.db"), model=model)
    memory.store(name="handbook", source="test",
                 text="Employees may work from home two days a week.\n\nThe canteen serves lunch at noon.")
    found = memory.search("remote working policy")
    assert found["results"] and "work from home" in found["results"][0]["text"], found


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        check_facts(folder)
        check_documents(folder)
        model = os.environ.get("KEPTDB_TEST_MODEL")
        if model:
            check_meaning(folder, model)
    print(f"keptdb {__version__}: all checks passed" + ("" if model else " (search by meaning not checked)"))
