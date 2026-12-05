import Foundation

/// The lines for the owner at the foot of a window (docs/mac-app.md "First
/// launch" and "Keeping the app current"), one at a time. A line that comes
/// while another is up waits for it, so a step the set-up left is not
/// written over by the news of a newer app, nor the news by the step.
public struct NoticeQueue<Notice> {
    private var waiting: [Notice] = []
    /// A line is up and has not had its time yet.
    public private(set) var showing = false

    public init() {}

    public var isEmpty: Bool { waiting.isEmpty }

    public mutating func add(_ notice: Notice) {
        waiting.append(notice)
    }

    /// The line to put up now: the oldest that waits, when none is up and
    /// the window can show one (`HubState.showsNotices`). The caller shows
    /// it and calls `shownLongEnough` when its time is over.
    public mutating func next(canShow: Bool) -> Notice? {
        guard canShow, !showing, !waiting.isEmpty else { return nil }
        showing = true
        return waiting.removeFirst()
    }

    /// The line that was up has had its time; the next may follow.
    public mutating func shownLongEnough() {
        showing = false
    }
}
