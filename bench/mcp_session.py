#!/usr/bin/env python3
"""Replay a multi-session coding project through the KeptDB server.

It talks to `keptdb-mcp` over standard input and output, the way an agent's
client does, and starts a new server process for every session, so nothing
carries over except the memory file.

  session 1  the agent stores 30 project notes and 6 settings
  session 2  a new agent answers 12 questions about the notes and 7 about settings
  session 3  two settings change
  session 4  a new agent is asked for the current and the earlier values

For each lookup it records whether the answer came back, how long the call
took, and how much text was returned, against the alternative of keeping
every note in one file that is loaded into the prompt each session.

usage: python3 bench/mcp_session.py <path to keptdb-mcp> [--model <embedding model>]
"""

import json
import os
import subprocess
import sys
import tempfile
import time

NOTES = [
    ("database", "We use SQLite, not Postgres. The app is single-tenant and we want no database server to run."),
    ("api-port", "The API server listens on port 8787 in development and behind the proxy in production."),
    ("sign-in", "Sign-in is by magic link sent over email. We rejected passwords because we do not want to store them."),
    ("hosting", "The app is deployed to Fly.io in the Frankfurt region, one machine, with a volume for the database file."),
    ("package-manager", "Use pnpm for all JavaScript packages. Do not commit a package-lock.json."),
    ("frontend", "The frontend is React with Vite. We tried Next.js first and dropped it because server rendering was not needed."),
    ("styling", "Styling is Tailwind. Component classes live next to the component, with no separate CSS files."),
    ("images", "Recipe photos are resized to 1200 pixels wide on upload and stored on the volume under /data/photos."),
    ("search", "Recipe search uses SQLite full-text search over the title and the ingredient list, not a separate search service."),
    ("units", "Quantities are stored in metric. Conversion to cups and ounces happens only when a recipe is displayed."),
    ("rate-limit", "The API allows 60 requests a minute per signed-in user and 10 a minute for anonymous visitors."),
    ("email", "Transactional email goes through Postmark. The sender address is hello@ at the app's domain."),
    ("backups", "The database file is copied to object storage every night at 02:00 UTC and kept for 30 days."),
    ("testing", "Tests run with Vitest. Database tests use an in-memory SQLite file, never the development database."),
    ("ci", "Continuous integration runs on GitHub Actions: lint, type check, then tests, on every pull request."),
    ("errors", "Unhandled errors are reported to Sentry. Validation errors are not reported, only logged."),
    ("ids", "Public identifiers are 12-character random strings. Numeric row ids never appear in URLs."),
    ("timezones", "All timestamps are stored in UTC and shown in the browser's own time zone."),
    ("sharing", "A recipe is private until its owner creates a share link. Share links can be revoked."),
    ("import", "Recipes can be imported from a web address. We parse schema.org Recipe data and fall back to nothing if it is missing."),
    ("dead-end-redis", "We tried Redis for session storage and removed it. Sessions are rows in SQLite; one less service to run."),
    ("dead-end-graphql", "We started with GraphQL and went back to plain REST. The schema was more work than the five endpoints needed."),
    ("migrations", "Schema changes are numbered SQL files in /migrations, applied in order at start-up. Never edit an applied file."),
    ("accessibility", "Every interactive element must be reachable by keyboard, and images need alt text from the recipe title."),
    ("mobile", "There is no native mobile app. The site is a progressive web app and works offline for saved recipes."),
    ("logging", "Logs are JSON lines on standard output. No log files are written inside the container."),
    ("secrets", "Secrets are set with the hosting provider's secrets command and read from the environment. No .env file in production."),
    ("pagination", "Lists are paginated by cursor, 24 items a page. Offset pagination is not used."),
    ("printing", "A recipe has a print layout with no navigation, large type and the ingredient list on the first page."),
    ("release", "Releases go out from the main branch. A tag starting with v triggers the deployment."),
]

# (question, a word or phrase that the right note contains)
QUESTIONS = [
    ("which database do we use", "SQLite, not Postgres"),
    ("what port does the API listen on", "8787"),
    ("how often are backups taken", "every night"),
    ("which package manager", "pnpm"),
    ("rate limit for anonymous visitors", "10 a minute"),
    ("where do logs go", "JSON lines"),
    ("how do people log in", "magic link"),
    ("did we consider a cache server for logins", "Redis"),
    ("how are pictures handled when someone adds them", "1200 pixels"),
    ("can someone use it without an internet connection", "works offline"),
    ("how do we change the table structure safely", "numbered SQL files"),
    ("what happens when the code crashes in production", "Sentry"),
]

SETTINGS = [
    ("api", "port", "8787"), ("app", "hosting_provider", "Fly.io"), ("app", "package_manager", "pnpm"),
    ("app", "database", "SQLite"), ("app", "email_provider", "Postmark"), ("app", "test_runner", "Vitest"),
]
DEFINITIONS = {
    "port": "the network port a service listens on", "hosting_provider": "where the app is deployed",
    "package_manager": "the tool used to install packages", "database": "the database the app stores its data in",
    "email_provider": "the service that sends the app's email", "test_runner": "the tool that runs the tests",
}
CHANGES = [("api", "port", "9090"), ("app", "hosting_provider", "Railway")]


class Session:
    """One agent session: one server process."""

    def __init__(self, command):
        start = time.perf_counter()
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        self.next_id = 0
        self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "replay", "version": "1"}})
        self.startup_ms = (time.perf_counter() - start) * 1000
        self.calls = []

    def request(self, method, params):
        self.next_id += 1
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params}) + "\n")
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())

    def call(self, tool, **arguments):
        start = time.perf_counter()
        reply = self.request("tools/call", {"name": tool, "arguments": arguments})
        text = reply["result"]["content"][0]["text"]
        self.calls.append((tool, (time.perf_counter() - start) * 1000, len(text)))
        return json.loads(text), text

    def close(self):
        self.process.stdin.close()
        self.process.wait(timeout=60)


def tokens(characters):
    return round(characters / 4)


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    folder = tempfile.mkdtemp(prefix="keptdb-session-")
    command = [sys.argv[1], os.path.join(folder, "memory.db")] + sys.argv[2:]
    every_call, startups = [], []

    def finish(session):
        every_call.extend(session.calls)
        startups.append(session.startup_ms)
        session.close()

    # Session 1: store.
    s = Session(command)
    for name, text in NOTES:
        s.call("store", name=f"notes/{name}", text=text, source="session 1", trust="user")
    for subject, attribute, value in SETTINGS:
        s.call("store", subject=subject, attribute=attribute, value=value, cardinality="one",
               definition=DEFINITIONS[attribute], new_attribute=True, source="session 1", trust="user")
    finish(s)

    # Session 2: a new process answers from memory alone.
    s = Session(command)
    first, top3, returned = 0, 0, 0
    for question, expected in QUESTIONS:
        reply, text = s.call("search", query=question, limit=3)
        results = [r["text"] for r in reply.get("results", [])]
        first += bool(results) and expected in results[0]
        top3 += any(expected in r for r in results)
        returned += len(text)
    settings_right = sum(s.call("fact", subject=a, attribute=b)[0].get("values") == [c] for a, b, c in SETTINGS)
    unknown = s.call("fact", subject="app", attribute="ci_provider")[0]["status"]
    finish(s)

    # Session 3: two settings change.
    s = Session(command)
    for subject, attribute, value in CHANGES:
        s.call("store", subject=subject, attribute=attribute, value=value, source="session 3", trust="user")
    finish(s)

    # Session 4: current and earlier values.
    s = Session(command)
    current = sum(s.call("fact", subject=a, attribute=b)[0].get("values") == [c] for a, b, c in CHANGES)
    earlier = 0
    for (subject, attribute, _), (_, _, old) in zip(CHANGES, [x for x in SETTINGS if (x[0], x[1]) in {(c[0], c[1]) for c in CHANGES}]):
        history = [f["value"] for f in s.call("timeline", subject=subject, attribute=attribute)[0].get("history", [])]
        earlier += len(history) == 2 and history[0] == old
    unchanged = sum(s.call("fact", subject=a, attribute=b)[0].get("values") == [c]
                    for a, b, c in SETTINGS if (a, b) not in {(x[0], x[1]) for x in CHANGES})
    finish(s)

    whole_file = sum(len(name) + len(text) + 8 for name, text in NOTES)
    lookups = [c for c in every_call if c[0] in ("search", "fact", "timeline")]
    lookup_ms = sorted(c[1] for c in lookups)
    print(f"notes stored: {len(NOTES)}; settings stored: {len(SETTINGS)}; sessions: 4 (a new server process each)")
    print(f"questions about notes, right note first: {first}/{len(QUESTIONS)}; in the top three: {top3}/{len(QUESTIONS)}")
    print(f"settings recalled in a new session: {settings_right}/{len(SETTINGS)}")
    print(f"a setting that was never stored: {unknown}")
    print(f"after two settings changed: current value {current}/{len(CHANGES)}, earlier value still in history {earlier}/{len(CHANGES)}, untouched settings {unchanged}/{len(SETTINGS) - len(CHANGES)}")
    print(f"text returned per question: about {tokens(returned / len(QUESTIONS))} tokens (three passages)")
    print(f"all {len(NOTES)} notes in one file: about {tokens(whole_file)} tokens, loaded every session")
    print(f"lookup time: median {lookup_ms[len(lookup_ms) // 2]:.2f} ms, slowest {lookup_ms[-1]:.2f} ms over {len(lookups)} calls")
    print(f"server start to ready: median {sorted(startups)[len(startups) // 2]:.0f} ms")


if __name__ == "__main__":
    main()
