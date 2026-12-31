import Foundation
import Testing
@testable import OracleCore

/// What the pages make of the server's answers: who stands where, and in which state
struct CatHouseTests {
  private func read<T: Decodable>(_ json: String) -> T { try! JSONDecoder().decode(T.self, from: Data(json.utf8)) }
  private func house(_ chats: String = "[]") -> CatHouse {
    var h = CatHouse()
    h.spaces = [CatHouse.Members(id: "clowder", name: "Clowder", bots: read(#"""
      [{"id":"clowder-siam","name":"Siam","title":"Splits the work · แบ่งงาน","team":"Lead","chief":true,"cwd":"/team/siam"},
       {"id":"clowder-manee","name":"Manee","title":"Writes · เขียน","team":"Words","cwd":"/team/manee"}]
      """#))]
    h.chats = read(chats)
    return h
  }
  private func row(_ id: String, _ at: Int, tag: String? = nil, cwd: String = "/x", said: String = "hello") -> String {
    #"{"sessionId":"\#(id)","firstPrompt":"\#(said)","lastModified":\#(at),"cwd":"\#(cwd)"\#(tag.map { #","tag":"purrbot:clowder:\#($0)""# } ?? "")}"#
  }
  private func body(_ h: CatHouse, _ id: String) -> Body? { h.bodies().first { $0.id == id } }

  @Test func aCatWithoutAChatStandsThereAllTheSame() {
    let all = house().bodies().sorted { $0.name < $1.name }
    #expect(all.map(\.name) == ["Manee", "Siam"] && all.map(\.status) == ["idle", "idle"] && all.map(\.changed) == [0, 0])
    #expect(all[1].isLead && all[1].role == "Splits the work · แบ่งงาน" && all[1].place == "Clowder/Lead")
  }
  @Test func aChatIsTheCatsByItsMarkOrByItsFolder() {
    let h = house("[\(row("a", 5, tag: "clowder-siam")),\(row("b", 6, cwd: "/team/manee")),\(row("c", 7, cwd: "/home/kim/shop"))]")
    #expect(body(h, "a")?.name == "Siam" && body(h, "a")?.cwd == "/team/siam")
    #expect(body(h, "b")?.name == "Manee")
    // nobody's folder has a place of its own
    #expect(body(h, "c")?.space == CatHouse.others && body(h, "c")?.name == "Shop")
    #expect(h.places(h.bodies()).map(\.id) == ["clowder", "others"] && h.places(h.bodies())[0].teams == ["Lead", "Words"])
    // and nobody who has a chat stands there a second time without one
    #expect(h.bodies().count == 3)
  }
  @Test func filesHaveTheirOwnNamesAndStandInNoTitle() {
    let there = "/home/purr/.cache/purrbot/uploads/20261231035423-a9761a7968054e3a-purr-list.txt"
    let h = house("[\(row("a", 5, tag: "clowder-siam", said: #"What is in it?\n\nAttached files: \#(there) (20261231035423-a9761a7968054e3a-purr-list.txt)"#))]")
    #expect(body(h, "a")?.title == "What is in it?")
    #expect(Transcript.staged("20261231035423-a9761a7968054e3a-purr-list.txt") == "purr-list.txt")
    #expect(Transcript.staged("20261231-notes.txt") == "20261231-notes.txt")
  }
  @Test func theModelThatAnswersComesFirstThenWhatWasAdded() {
    let c: WireChoice = read(#"""
      {"engine":"thclaws","engineName":"thClaws","now":"zai/glm-5.3","isChosen":true,"rows":[
       {"value":"zai/glm-5.4","name":"GLM-5.4","service":"Z.ai","context":262144},{"value":"zai/glm-5.3","name":"GLM-5.3","service":"Z.ai","context":1000000},
       {"value":"own/tiny","name":"tiny","service":"The box upstairs"}]}
      """#)
    #expect(c.ordered.map(\.name) == ["GLM-5.3", "tiny", "GLM-5.4"] && c.current?.size == "1M")
    #expect(c.rows[0].size == "262k" && c.rows[2].size == nil)
    // one that is offered no more still has its name, and stands first
    var gone = c; gone.now = "old/Qwen/one"
    #expect(gone.current?.name == "one" && gone.current?.service == "old" && gone.ordered.count == 4 && gone.ordered[0].value == "old/Qwen/one")
    gone.now = nil
    #expect(gone.current == nil && gone.ordered.map(\.name) == ["tiny", "GLM-5.4", "GLM-5.3"])
  }
  @Test func whatPressesMostIsTold() {
    var h = house("[\(row("a", 5, tag: "clowder-siam")),\(row("b", 6, tag: "clowder-siam")),\(row("c", 7, tag: "clowder-siam")),\(row("d", 8, tag: "clowder-siam"))]")
    h.seen = ["a": 5, "b": 6, "c": 7]
    h.works = ["b"]
    h.asks = [read(#"{"id":"q","session":"c","cwd":"/team/siam","tool":"Bash","at":9}"#)]
    #expect(["a", "b", "c", "d"].map { body(h, $0)?.status } == ["idle", "working", "blocked", "done"])
  }
  @Test func onlyTheLastChatsStandInACardAndAnyThatIsAtWork() {
    var h = house("[\((1...20).map { row("s\($0)", $0, tag: "clowder-siam") }.joined(separator: ","))]")
    h.works = ["s1"]
    let there = Set(h.bodies().filter { $0.name == "Siam" }.map(\.id))
    #expect(there == Set((13...20).map { "s\($0)" } + ["s1"]))
  }
  @Test func aChatThatWasBegunHereKeepsItsSeat() {
    var h = house()
    h.drafts = [CatHouse.Draft(id: "new-1", whose: h.cats[0])]
    #expect(body(h, "new-1")?.seat == "new-1")
    // its first words gave it an id
    h.drafts = []
    h.seats = ["a": "new-1"]
    h.chats = read("[\(row("a", 5, tag: "clowder-siam"))]")
    #expect(body(h, "a")?.seat == "new-1")
  }
  @Test func theWordsOfBeforeAndOfNowBothMeanAnErrand() {
    for house in ["purrbot", "purrclaws"] {
      let s: [WireSession] = read("[\(row("t", 5, said: "Task from you (\(house) task t9): write it")),\(row("r", 6, said: "You are Siam in the \(house) room \\\"Desk\\\". People"))]")
      #expect(s[0].task == "t9" && s[0].isErrand && s[1].isErrand && s[1].task == nil)
    }
  }
  @Test func aTaskHasNoChatOfItsOwnUnlessItWorksOrAsks() {
    var h = house("[\(row("t", 5, tag: "clowder-manee", said: "Task from you (purrbot task t1): write it"))]")
    h.tasks = [read(#"{"id":"t1","title":"Write it","workspace":"clowder","bot":"clowder-manee","status":"doing","createdAt":1}"#)]
    #expect(body(h, "t") == nil)
    h.works = ["t"]
    #expect(body(h, "t")?.title == "Write it" && body(h, "t")?.status == "working")
    #expect(h.jobs.map(\.bot) == ["manee"] && h.jobs[0].state == .doing)
  }
  @Test func aCardBeforeItsChat() {
    var h = house()
    h.asks = [read(#"{"id":"q","session":"new","cwd":"/team/manee","tool":"Bash","at":9}"#)]
    #expect(body(h, "new")?.name == "Manee" && body(h, "new")?.status == "blocked")
  }
  @Test func aQuestionOfItsOwnHasItsAnswersAndAToolFour() {
    let tool: WireApproval = read(#"{"id":"q","session":"a","tool":"Bash","input":{"command":"ls"},"at":1}"#), m = CatHouse.menu(tool, said: [], own: { _ in "own" })
    #expect(m.options.map(\.n) == [1, 2, 3, 4] && m.options.last?.text == true && m.card?.id == "q")
    let own: WireApproval = read(#"{"id":"q","session":"a","tool":"AskUserQuestion","input":{"questions":[{"question":"Tea?","options":[{"label":"Yes"},{"label":"No"}]},{"question":"Milk?","options":[{"label":"Yes"}]}]},"at":1}"#)
    #expect(CatHouse.menu(own, said: [], own: { _ in "own" }).question?.first?.contains("Tea?") == true)
    #expect(CatHouse.menu(own, said: ["one"], own: { _ in "own" }).question?.first?.contains("Milk?") == true)
  }
  @Test func aGroupStandsApart() {
    var h = house()
    h.groups = [read(#"{"id":"r","name":"Plans","workspace":"clowder","members":["clowder-siam"],"createdAt":1,"last":{"id":"m","at":4,"from":"clowder-siam","name":"Siam","text":"**Done**"}}"#)]
    let g = body(h, "g:r")
    #expect(g?.space == CatHouse.rooms && g?.name == "Plans" && g?.title == "Done" && g?.status == "done")
  }
}

struct TranscriptTests {
  /// a no of the person is no failure of the tool
  @Test(arguments: ["Bash did not run: the answer was no. The human said no: later", "The human said no.", "the turn was stopped"]) func aRefusal(_ s: String) { #expect(Transcript.isRefusal(s)) }
  /// omp's small names are the same tools
  @Test func aToolByItsSmallName() {
    let m = Transcript.messages([WireMessage(role: "assistant", uuid: "a", blocks: [WireBlock(type: "tool_use", id: "t", name: "bash", input: .object(["command": .string("df -h")]))])])
    #expect(m.first?.steps.first?.tool == "Bash" && m.first?.steps.first?.detail == "df -h")
  }
  @Test func aFailureIsNoRefusal() { #expect(!Transcript.isRefusal("bash: foo: command not found")) }
}
