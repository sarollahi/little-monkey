// Asks Connections.swift what Safari would ask, in the sandbox of the extension.
import Foundation

func ask(_ step: String, _ more: [String: Any] = [:], connection: String = "a") -> [String: Any] {
    let done = DispatchSemaphore(value: 0)
    var answer: [String: Any] = [:]
    Connections.shared.answer(["connection": connection, "step": step].merging(more) { $1 }) {
        answer = $0
        done.signal()
    }
    guard done.wait(timeout: .now() + 40) == .success else { fail("no answer to \(step)") }
    return answer
}

func fail(_ what: String) -> Never {
    print("FAILED: \(what)")
    exit(1)
}

func expect(_ holds: Bool, _ what: String, _ found: Any? = nil) {
    if !holds { fail("\(what); found \(String(describing: found))") }
    print("ok: \(what)")
}

func messages(_ answer: [String: Any]) -> [[String: Any]] {
    (answer["messages"] as? [String] ?? []).map { try! JSONSerialization.jsonObject(with: Data($0.utf8)) as! [String: Any] }
}

expect(ask("wait")["closed"] as? Bool == true, "nothing waits on a connection that was never opened")
let opened = ask("open")
expect(opened.isEmpty, "the app's program starts", opened)
let first = messages(ask("wait")).first ?? [:]
expect(first["arguments"] as? [String] == ["safari-web-extension://com.littlemonkey.app.safari"], "it knows that Safari started it", first)
expect(first["inside"] as? Bool == true, "it reaches the folder of the bridge", first)
expect(first["outside"] as? Bool == false, "it reaches nothing beside that", first)

expect(ask("send", ["message": #"{"text":"Grüße 🐒","none":null}"#]).isEmpty, "a message goes in")
let back = messages(ask("wait")).first?["got"] as? [String: Any]
expect(back?["text"] as? String == "Grüße 🐒", "and comes back as it was", back)

// More than one answer takes, as the parts of a file are.
let part = String(repeating: "x", count: 700_000)
for number in 1...4 { _ = ask("send", ["message": #"{"number":\#(number),"part":"\#(part)"}"#]) }
var numbers: [Int] = [], answers = 0
while numbers.count < 4 {
    answers += 1
    for message in messages(ask("wait")) {
        let got = message["got"] as! [String: Any]
        expect((got["part"] as! String).count == part.count, "a large message is whole")
        numbers.append(got["number"] as! Int)
    }
}
expect(numbers == [1, 2, 3, 4] && answers > 1, "large ones arrive in order and not all at once", [numbers, [answers]])

expect(ask("open", connection: "b").isEmpty, "a second Safari profile has a connection of its own")
let began = Date()
_ = ask("wait", connection: "b")
expect(messages(ask("wait", connection: "b")).isEmpty && -began.timeIntervalSinceNow > 15, "with nothing to say, the answer comes after a while")

_ = ask("send", ["message": #"{"end":true}"#])
expect(ask("wait")["closed"] as? Bool == true, "the end of the program ends the connection")
expect(ask("send", ["message": "{}"])["closed"] as? Bool == true, "and nothing goes in after that")
print("all passed")
exit(0)
