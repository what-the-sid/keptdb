"""A chat assistant that remembers its user between conversations.

Run it:  python assistant_memory.py
It prints what the assistant knows at each step. Nothing here calls a
language model; the last step shows the text you would hand to one.
"""
import os
import tempfile

from keptdb import Memory

path = os.path.join(tempfile.mkdtemp(), "assistant.db")
# The model is optional (30 MB, downloaded once). With it, search matches
# meaning as well as words.
memory = Memory(path, model="minishlab/potion-base-8M")

# --- January: Maya tells the assistant about herself -----------------------
memory.set("maya", "diet", "vegetarian", since="2026-01-10", source="chat, 10 Jan")
memory.set("maya", "city", "Bengaluru", since="2026-01-10", source="chat, 10 Jan")
memory.add("maya", "allergy", "peanuts", since="2026-01-10", source="chat, 10 Jan")

# --- March: things change ---------------------------------------------------
memory.set("maya", "diet", "vegan", since="2026-03-02", source="chat, 2 Mar")
memory.add("maya", "allergy", "shellfish", since="2026-03-02", source="chat, 2 Mar")

print("diet now:        ", memory.get("maya", "diet"))
print("allergies now:   ", memory.get("maya", "allergy"))
print("diet in February:", memory.get("maya", "diet", at="2026-02-01"))
print("diet history:    ", [(h["value"], h["since"], h["until"]) for h in memory.history("maya", "diet")])

# --- The model guesses something. A guess cannot replace what Maya said. ----
guess = memory.set("maya", "diet", "keto", since="2026-04-01", trust="agent",
                   source="guessed from a recipe she opened")
print("guess believed?  ", not guess["held"])
print("diet now:        ", memory.get("maya", "diet"))
print("status:          ", memory.fact("maya", "diet")["status"])

# --- Something nobody told the assistant ------------------------------------
print("employer:        ", memory.get("maya", "employer"))

# --- Longer notes, found by meaning -----------------------------------------
memory.save("maya/notes", source="chat, 2 Mar", text=(
    "Maya cooks for four people on Sundays and likes meals that take under 40 minutes.\n\n"
    "She is training for a half marathon in October and runs on Tuesday and Friday mornings.\n\n"
    "Her sister Priya visits in the first week of every month."))
print("search:          ", memory.find("how long should a recipe take", limit=1))

# --- What the assistant hands to the language model -------------------------
question = "Suggest a dinner for Sunday."
context = "\n".join([
    f"Diet: {memory.get('maya', 'diet')}",
    f"Allergies: {', '.join(memory.get('maya', 'allergy'))}",
    f"City: {memory.get('maya', 'city')}",
    "Notes: " + " ".join(memory.find(question, limit=2)),
])
print("\n--- prompt ---\n" + context + "\n\nUser: " + question)
