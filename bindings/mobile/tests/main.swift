// A check of the Swift bindings, run on the Mac against the same library an
// app would link. Usage: see bindings/mobile/README.md.
import Foundation

func check(_ condition: Bool, _ what: String) {
    if !condition {
        print("FAILED: \(what)")
        exit(1)
    }
}

final class Progress: DownloadListener {
    var last: UInt64 = 0
    func progress(bytesDone: UInt64, bytesTotal: UInt64) -> Bool {
        last = bytesDone
        return true
    }
}

let folder = FileManager.default.temporaryDirectory.appendingPathComponent("keptdb-swift-\(ProcessInfo.processInfo.processIdentifier)")
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
defer { try? FileManager.default.removeItem(at: folder) }
let day: Int64 = 86_400_000
let withModel = CommandLine.arguments.contains("--model")

let config = Config(
    modelDir: folder.appendingPathComponent("models").path,
    limits: Limits(maxDownloadMb: 50, maxModelMemoryMb: 64, maxSearchMs: nil),
    unloadAfterSeconds: 30,
    fastWrites: true)
let memory = try Memory.open(path: folder.appendingPathComponent("memory.db").path, config: config)

// Facts: replaced, kept in history, guarded by trust.
do {
    _ = try memory.put(subject: "Asha", attribute: "lives_in", value: "Kochi", validFrom: day, trust: .user, source: "chat")
    check(false, "an unknown attribute was accepted")
} catch KeptError.UnknownAttribute(let attribute) {
    check(attribute == "lives_in", "the error names the attribute")
}
try memory.defineAttribute(name: "lives_in", cardinality: .one, definition: "the city a person lives in")
_ = try memory.put(subject: "Asha", attribute: "lives_in", value: "Kochi", validFrom: day, trust: .user, source: "chat")
let pune = try memory.put(subject: "Asha", attribute: "lives_in", value: "Pune", validFrom: 5 * day, trust: .user, source: "chat")
check(try memory.fact(subject: "Asha", attribute: "lives_in").facts.first?.value == "Pune", "the new value replaced the old one")
check(try memory.factAt(subject: "Asha", attribute: "lives_in", at: 3 * day).facts.first?.value == "Kochi", "the old value is in the past")
check(try memory.fact(subject: "Asha", attribute: "works_at").status == .notRecorded, "an unknown fact is not recorded")

let paris = try memory.put(subject: "Asha", attribute: "lives_in", value: "Paris", validFrom: 9 * day, trust: .web, source: "a blog")
check(paris.held, "a weaker source is held")
check(try memory.fact(subject: "Asha", attribute: "lives_in").status == .conflicting, "the dispute is reported")
check(try memory.disputes().first?.held.value == "Paris", "the dispute is listed")
check(try memory.resolve(heldId: paris.id, accept: false).status == .found, "the dispute is settled")
try memory.undo(write: pune.write)
check(try memory.fact(subject: "Asha", attribute: "lives_in").facts.first?.value == "Kochi", "undo took the move back")

// Documents and keyword search, with no model.
_ = try memory.storeDocument(name: "handbook", text: "Employees may work from home two days a week.\n\nThe canteen serves lunch at noon.", trust: .document, source: "test")
let second = try memory.storeDocument(name: "handbook", text: "Employees may work from home three days a week.\n\nThe canteen serves lunch at noon.", trust: .document, source: "test")
check(second.version == 2 && second.newPassages == 1, "a second version stores only the changed passage")
check(try memory.readDocument(name: "handbook", version: 1)?.contains("two days") == true, "the first version is kept")
let lunch = try memory.search(query: "canteen lunch", limit: 3)
check(lunch.status == .found && !lunch.usedModel, "keyword search needs no model")

var status = try memory.status()
check(status.allowed == .meaning && status.active == .keyword && status.modelFiles == .missing, "the model is allowed but not downloaded")
check(status.modelDownloadBytesLeft == 30_920_628 && status.passagesWaitingForModel == 3, "the status says what is waiting")
print("without a model: \(status.notes)")

// Limits that rule the model out are reported, not silently applied.
let tight = Config(modelDir: folder.appendingPathComponent("models").path, limits: Limits(maxDownloadMb: 10, maxModelMemoryMb: nil, maxSearchMs: nil), unloadAfterSeconds: 0, fastWrites: true)
let limited = try Memory.open(path: folder.appendingPathComponent("limited.db").path, config: tight)
check(try limited.status().allowed == .keyword, "a 10 MB limit rules the model out")
print("with a 10 MB download limit: \(try limited.status().notes)")

if withModel {
    let progress = Progress()
    try memory.downloadModel(listener: progress)
    check(progress.last == 30_920_628, "the listener saw the whole download")
    let found = try memory.search(query: "remote working policy", limit: 3)
    check(found.usedModel && found.passages.first?.text.contains("work from home") == true, "search by meaning finds the paraphrase")
    status = try memory.status()
    check(status.active == .meaning && status.modelLoaded && status.passagesWaitingForModel == 0, "the model is in use")
    print(String(format: "with the model: load %.0f ms, search %.2f ms", found.modelLoadMillis, found.millis))
    check(memory.releaseMemory(), "the model was released")
    check(try !memory.status().modelLoaded, "the model is no longer loaded")
}
print("swift bindings: all checks passed" + (withModel ? "" : " (model not downloaded; pass --model to include it)"))
