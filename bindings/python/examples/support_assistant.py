"""A support assistant that remembers customers.

Run it: python support_assistant.py
It prints what each step returns. Nothing here calls a language model; the
last step shows the text you would hand to one.
"""

import os
import tempfile

from keptdb import Memory

folder = tempfile.mkdtemp()
# The model (30 MB, downloaded once) lets search match meaning, not only words.
memory = Memory(os.path.join(folder, "support.db"), model="minishlab/potion-base-8M")

# 1. Say once what kinds of fact exist. "one" means a customer has a single
#    value at a time; "many" means values add up.
memory.store(subject="acme", attribute="plan", value="Pro", cardinality="one",
             definition="the subscription plan a customer is on",
             valid_from="2026-01-05", trust="tool", source="billing system")
memory.store(subject="acme", attribute="uses_integration", value="Slack", cardinality="many",
             definition="an integration the customer has turned on",
             valid_from="2026-01-05", trust="tool", source="billing system")

# 2. Things change. The customer upgrades and turns on another integration.
memory.store(subject="acme", attribute="plan", value="Enterprise",
             valid_from="2026-03-01", trust="tool", source="billing system")
memory.store(subject="acme", attribute="uses_integration", value="Jira",
             valid_from="2026-03-10", trust="user", source="chat with Dana, 10 March")

print("1. plan now:           ", memory.fact("acme", "plan")["values"])
print("2. integrations:       ", memory.fact("acme", "uses_integration")["values"])

# 3. A billing question about the past: what were they on in February?
february = memory.timeline("acme", "plan", at="2026-02-15")
print("3. plan on 15 Feb:     ", february["values"])

# 4. A scraped web page disagrees with the billing system. It does not win.
memory.store(subject="acme", attribute="plan", value="Free",
             valid_from="2026-04-01", trust="web", source="a directory listing")
answer = memory.fact("acme", "plan")
print("4. after a web claim:  ", answer["status"], answer["values"],
      "| disputed by:", [d["value"] + " (" + d["source"] + ")" for d in answer["disputed_by"]])

# 5. Something nobody told us. The assistant can say so instead of guessing.
print("5. account manager:    ", memory.fact("acme", "account_manager")["status"])

# 6. Help articles are documents: versioned, and searched by keyword or meaning.
memory.store(name="help/exports", source="help centre",
             text="Reports can be exported as CSV or PDF from the Reports page.\n\n"
                  "Exports are limited to 10,000 rows on the Pro plan.")
memory.store(name="help/exports", source="help centre, April update",
             text="Reports can be exported as CSV or PDF from the Reports page.\n\n"
                  "Exports are limited to 50,000 rows on the Pro plan.")
hit = memory.search("how many rows can I export")
print("6. search:             ", hit["status"], "->", hit["results"][0]["text"])
print("   the earlier version:", memory.read("help/exports", version=1)["text"].split("\n\n")[1])

# 7. What you hand to the language model: current facts with their sources,
#    and only the passages that matter.
facts = [f'{f["attribute"]} = {f["value"]} (since {f["valid_from"]}, from {f["source"]})'
         for attribute in ("plan", "uses_integration")
         for f in memory.fact("acme", attribute)["facts"]]
context = "Known about acme:\n- " + "\n- ".join(facts) + "\n\nRelevant help text:\n- " + hit["results"][0]["text"]
print("7. context for the model:\n" + context)
