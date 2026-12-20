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


def check_pdf(folder):
    handbook = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", "tests", "data", "handbook.pdf")
    memory = Memory(os.path.join(folder, "pdf.db"))
    assert memory.save_file(handbook) == 1
    assert memory.save_file(handbook) == 1, "the same file again is not a new version"
    assert memory.find("paid leave") == ["Leave\nEmployees receive 25 days of paid leave each year."]
    hit = memory.search(query="paid leave")["results"][0]
    assert (hit["item"], hit["page"]) == ("handbook.pdf", 2), hit
    assert memory.search(query="local transport")["results"][0]["page"] == 3
    assert memory.save_file(handbook, name="staff/handbook") == 1
    photo = os.path.join(folder, "photo.jpg")
    with open(photo, "wb") as f:
        f.write(bytes([0xFF, 0xD8, 0xFF, 0xE0, 0, 16]))
    try:
        memory.save_file(photo)
        raise AssertionError("a photo was stored")
    except ValueError as e:
        assert "not a PDF and not plain text" in str(e), e


def check_context(folder):
    memory = Memory(os.path.join(folder, "context.db"))
    memory.set("Maya", "diet", "vegan", source="Maya, in chat")
    memory.add("Maya", "allergy", "peanuts")
    memory.add("Maya", "allergy", "shellfish")
    memory.set("Maya", "diet", "keto", trust="agent", source="a guess")
    memory.set("Arjun", "diet", "omnivore")
    memory.save("maya/notes", "Maya cooks for four people on Sundays.\n\nShe runs on Tuesdays.")
    text = memory.context("Help me find recipes based on Maya")
    assert text.startswith("Known about Maya:\n- allergy: peanuts, shellfish\n- diet: vegan\n- Unconfirmed, do not rely on it: diet keto (a guess)\nNotes:\n- Note maya/notes: Maya cooks for four people on Sundays."), text
    assert "Arjun" not in text and "omnivore" not in text
    assert memory.context("Help me find recipes based on Priya") == ""
    assert len(memory.context("Help me find recipes based on Maya", max_chars=60)) <= 60


def check_suggest(folder):
    memory = Memory(os.path.join(folder, "suggest.db"))
    memory.set("Maya", "diet", "vegan")
    memory.set("Maya", "city", "Pune")
    memory.add("Maya", "allergies", "peanuts")
    memory.set("Arjun", "city", "Delhi")
    assert memory.suggest() == ["What is Arjun's city?", "What are Maya's allergies?", "What is Maya's city?", "What is Maya's diet?"], memory.suggest()
    assert memory.suggest("what is may") == ["What is Maya's city?", "What is Maya's diet?"]
    assert memory.suggest(limit=1) == ["What is Arjun's city?"]
    answer = memory.ask("What is Maya's diet?")
    assert answer.suggest() == ["What are Maya's allergies?", "What is Maya's city?"] == answer.also_ask
    assert memory.ask(answer.suggest()[0]).values == ["peanuts"]
    assert memory.ask("Where is the moon?").suggest() == []


def check_read_from(folder):
    here = os.getcwd()
    os.makedirs(os.path.join(folder, "src"))
    os.chdir(folder)
    try:
        with open("src/config.py", "w") as f:
            f.write("PORT = 8080\n")
        memory = Memory("probes.db")
        memory.set("orion", "api_port", 8080, read_from="src/config.py")
        assert memory.get("orion", "api_port") == "8080"
        with open("src/config.py", "w") as f:
            f.write("PORT = 9090\n")
        assert memory.get("orion", "api_port") == "9090"
        assert memory.ask("What is orion's api port?").startswith("orion's api port is 9090"), memory.ask("What is orion's api port?")
        assert [f["value"] for f in memory.history("orion", "api_port")] == ["8080", "9090"]
        with open("src/config.py", "w") as f:
            f.write("API_PORT = 7000\n")
        assert memory.get("orion", "api_port") == "9090"
        assert memory.probes()[0]["could_not_check"] == "src/config.py no longer says it the way it did"
        memory.set("orion", "api_port", 7000, read_from=("src/config.py", r"API_PORT = (\d+)"))
        assert memory.probes()[0]["could_not_check"] is None
    finally:
        os.chdir(here)


def check_file_links(folder):
    here = os.getcwd()
    os.chdir(folder)
    try:
        os.makedirs("src")
        with open("src/export.py", "w") as f:
            f.write("LIMIT = 50000\n")
        with open("src/queue.py", "w") as f:
            f.write("QUEUE = 'postgres'\n")
        memory = Memory("links.db")
        memory.save("notes/export", "The export in src/export.py times out above 50,000 rows.")
        memory.save("notes/queue", "We dropped Redis for the job queue.", files=["src/queue.py"])
        assert memory.stale() == {}
        with open("src/export.py", "a") as f:
            f.write("# paginated\n")
        os.remove("src/queue.py")
        assert memory.stale() == {"notes/export": ["src/export.py changed"], "notes/queue": ["src/queue.py no longer exists"]}
        found = memory.search(query="export times out")["results"][0]
        assert found["may_be_out_of_date"] == ["src/export.py changed"], found
        assert memory.confirm("notes/export") == 1 and "notes/export" not in memory.stale()
        try:
            memory.save("notes/bad", "x", files=["../outside.py"])
            raise AssertionError("a path outside the folder was accepted")
        except Exception as e:
            assert "not a path inside" in str(e), e
        assert memory.read(name="notes/bad")["status"] == "not_recorded"
    finally:
        os.chdir(here)


def check_short_calls(folder):
    memory = Memory(os.path.join(folder, "short.db"))
    memory.set("maya", "city", "Kochi", since="2024-01-10")
    memory.set("maya", "city", "Pune", since="2025-06-01")
    memory.add("maya", "allergy", "peanuts", since="2024-01-10")
    memory.add("maya", "allergy", "shellfish", since="2025-01-01")
    assert memory.get("maya", "city") == "Pune"
    assert memory.get("maya", "city", at="2024-08-01") == "Kochi"
    assert memory.get("maya", "city", at="2020-01-01") is None
    assert sorted(memory.get("maya", "allergy")) == ["peanuts", "shellfish"]
    assert memory.get("maya", "employer") is None and memory.history("maya", "employer") == []
    assert [(h["value"], h["until"]) for h in memory.history("maya", "city")] == [("Kochi", "2025-06-01"), ("Pune", None)]
    assert memory.remove("maya", "allergy", "shellfish") and memory.get("maya", "allergy") == ["peanuts"]
    guess = memory.set("maya", "city", "Paris", since="2026-01-01", trust="agent", source="a guess")
    assert guess["held"] and memory.get("maya", "city") == "Pune"
    assert memory.why("maya", "city").splitlines() == [
        "Pune: since 2025-06-01, from user (no source given)",
        "not believed: Paris, from agent (a guess): lower trust than the fact it disputes"]
    assert memory.why("maya", "employer") == "nothing recorded"
    asked = memory.ask("Is Maya in Pune now?")
    assert asked.startswith("Yes. maya's city is Pune, since 2025-06-01") and asked.yes is True and asked.status == "conflicting"
    assert memory.ask("What was maya's city in August 2024?").values == ["Kochi"]
    assert memory.ask("What is maya's employer?").status in ("unclear", "not_recorded")
    assert memory.ask("Does maya have a peanuts allergy?").yes is True
    first = memory.ask("What is maya's city?")
    then = first.ask("and in August 2024?")
    assert (then.values, then.via) == (["Kochi"], "context")
    assert then.ask("what about her allergies?").values == ["peanuts"]
    assert memory.teach("Where does maya stay?", "city") == "stay" and memory.ask("Where does maya stay?").via == "taught"
    assert memory.wordings() == {"stay": "city"} and memory.unteach("stay") and memory.wordings() == {}
    assert memory.ask("What was maya's city last year?", now="2025-03-01").values == ["Kochi"]
    # News about the past takes its place in the past.
    memory.set("maya", "city", "Goa", since="2024-09-01")
    assert memory.get("maya", "city") == "Pune" and memory.get("maya", "city", at="2025-01-01") == "Goa"
    for wrong in (lambda: memory.add("maya", "city", "Goa"), lambda: memory.set("maya", "allergy", "dust")):
        try:
            wrong()
            raise AssertionError("the wrong kind of write was accepted")
        except ValueError:
            pass
    assert memory.save("notes", "Maya likes long walks.\n\nHer dog is called Biscuit.") == 1
    assert memory.find("dog") == ["Her dog is called Biscuit."]
    # A second handle on the same file learns the attributes from the file.
    assert Memory(os.path.join(folder, "short.db")).get("maya", "allergy") == ["peanuts"]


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
        check_short_calls(folder)
        check_file_links(folder)
        check_read_from(os.path.join(folder, "probes"))
        check_suggest(folder)
        check_context(folder)
        check_pdf(folder)
        check_documents(folder)
        model = os.environ.get("KEPTDB_TEST_MODEL")
        if model:
            check_meaning(folder, model)
    print(f"keptdb {__version__}: all checks passed" + ("" if model else " (search by meaning not checked)"))
