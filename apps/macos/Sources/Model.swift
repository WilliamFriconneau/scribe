// SPDX-License-Identifier: AGPL-3.0-only
// The transcription on this Mac, without a server: the speech model, brought
// once when the person says so, then each audio of the folder read in turn.
// What waits is written in the notes themselves: a quit loses nothing.

import SwiftUI
import CryptoKit

@MainActor
final class Model: ObservableObject {
    enum State: Equatable { case absent, downloading(Double), ready, failed }

    /// whisper.cpp's large-v3-turbo, quantized. One version, checked whole.
    private nonisolated static let source = URL(string: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin")!
    private nonisolated static let checksum = "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2"
    nonisolated static let bytes: Int64 = 574_041_195

    private nonisolated static var file: URL {
        #if DEBUG
        // The trials bring a small one.
        if let chosen = ProcessInfo.processInfo.environment["SCRIBE_FAKE_MODEL"] { return URL(fileURLWithPath: chosen) }
        #endif
        return AppPaths.base.appendingPathComponent("modeles", isDirectory: true)
            .appendingPathComponent("ggml-large-v3-turbo-q5_0.bin")
    }

    @Published private(set) var state: State = FileManager.default.fileExists(atPath: Model.file.path) ? .ready : .absent
    /// The note being read, and how far.
    @Published private(set) var loaded: String?
    @Published private(set) var progress = 0
    /// Notes whose audio could not be read, until the person tries again.
    @Published private(set) var failedNotes: Set<String> = []

    private var task: URLSessionDownloadTask?
    private var followUp: NSKeyValueObservation?

    var busy: Bool { loaded != nil }

    static var size: String { bytes.formatted(.byteCount(style: .queue)) }

    // MARK: The model

    func download() {
        switch state {
        case .ready, .downloading: return
        case .absent, .failed: break
        }
        state = .downloading(0)
        let task = URLSession.shared.downloadTask(with: Self.source) { [weak self] received, response, _ in
            // Off the main thread; the file is only here during this call.
            let valid = (response as? HTTPURLResponse)?.statusCode == 200 && received.map(Self.install) == true
            Task { @MainActor in self?.downloadFinished(valid) }
        }
        followUp = task.progress.observe(\.fractionCompleted) { [weak self] progressUpdate, _ in
            let isLeaving = progressUpdate.fractionCompleted
            Task { @MainActor in
                if case .downloading = self?.state { self?.state = .downloading(isLeaving) }
            }
        }
        self.task = task
        task.resume()
    }

    func cancel() {
        task?.cancel()
        downloadFinished(false)
        state = .absent
    }

    private func downloadFinished(_ valid: Bool) {
        // Cancelled meanwhile: that answer stands.
        guard case .downloading = state else { return }
        followUp = nil
        task = nil
        state = valid ? .ready : .failed
        if valid { read() }
    }

    private nonisolated static func install(_ received: URL) -> Bool {
        guard let lookup = try? FileHandle(forReadingFrom: received) else { return false }
        defer { try? lookup.close() }
        var digest = SHA256()
        while let segment = try? lookup.read(upToCount: 1 << 22), !segment.isEmpty { digest.update(data: segment) }
        guard digest.finalize().map({ String(format: "%02x", $0) }).joined() == checksum else { return false }
        let place = file
        do {
            try FileManager.default.createDirectory(at: place.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? FileManager.default.removeItem(at: place)
            try FileManager.default.moveItem(at: received, to: place)
            return true
        } catch {
            return false
        }
    }

    // MARK: The reading

    /// Reads the next audio that waits in the folder, and so on.
    func read() {
        guard state == .ready, loaded == nil, AppSettings.folderMode,
              let note = AppState.folder.notes?.last(where: { $0.waiting && $0.audio != nil && !failedNotes.contains($0.id) }),
              let audio = note.audio
        else { return }
        loaded = note.id
        progress = 0
        let folder = AppSettings.folder
        let keep = Preferences.keepAudio
        Task {
            let valid = await Task.detached(priority: .userInitiated) {
                await Self.transcribe(folder, note.path, URL(fileURLWithPath: audio), keep)
            }.value
            loaded = nil
            if !valid { failedNotes.insert(note.id) }
            AppState.folder.refresh()
            AppDelegate.leave()
        }
    }

    func retry(_ note: String) {
        failedNotes.remove(note)
        read()
    }

    private nonisolated static func transcribe(_ folder: String, _ note: String, _ audio: URL, _ keep: Bool) async -> Bool {
        let raw = FileManager.default.temporaryDirectory.appendingPathComponent("scribe-\(UUID().uuidString).pcm")
        defer { try? FileManager.default.removeItem(at: raw) }
        guard (try? await Mixing.forModel(audio, towards: raw)) != nil else { return false }
        let threads = UInt32(max(1, min(8, ProcessInfo.processInfo.activeProcessorCount - 2)))
        guard let parsed = scribe_transcribe(file.path, raw.path, threads, { percent in
            Task { @MainActor in AppState.model.progress = Int(percent) }
        }) else { return false }
        defer { scribe_text_free(parsed) }
        let nothing = String(localized: "Aucune parole dans cet enregistrement.")
        return scribe_folder_write_text(folder, note, parsed, keep, nothing) == 0
    }
}

/// The model in the settings: there, coming, or to bring.
struct ModelStateView: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        switch model.state {
        case .ready:
            Label("Prête", systemImage: "checkmark.circle.fill").symbolRenderingMode(.multicolor)
        case .downloading(let isLeaving):
            ProgressView(value: isLeaving).frame(width: 90)
            Button("Annuler", role: .cancel) { model.cancel() }
        case .failed:
            Label("Téléchargement interrompu", systemImage: "exclamationmark.triangle.fill").symbolRenderingMode(.multicolor)
            Button("Réessayer") { model.download() }
        case .absent:
            Button("Télécharger (\(Model.size))") { model.download() }
        }
    }
}

/// Over the folder's notes, when some wait for the model.
struct ModelBanner: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        if model.state != .ready {
            VStack(spacing: 0) {
                HStack(spacing: 12) {
                    Label("Pour transcrire sur ce Mac, Scribe télécharge une fois son modèle de reconnaissance de la parole : \(Model.size), depuis Hugging Face. Vos audios restent sur ce Mac.", systemImage: "text.bubble")
                        .fixedSize(horizontal: false, vertical: true)
                        // With no floor on the width, the smallest window size
                        // wraps this text word by word: the content grows past
                        // the window, which then shows nothing.
                        .frame(minWidth: 220, maxWidth: .infinity, alignment: .leading)
                    ModelStateView()
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                Divider()
            }
            .background(.bar)
        }
    }
}
