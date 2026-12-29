// SPDX-License-Identifier: AGPL-3.0-only
// The audio's changes of form: a recording's files into one, and an audio
// into what the speech model reads. Never on the main thread.

import AVFoundation

enum Mixing {
    /// Both sides at their own time, in one AAC file made for voices: some
    /// 22 MB an hour. `cible` only appears whole.
    static func mix(_ folder: URL, start: Date, towards target: URL) async throws {
        let composition = AVMutableComposition()
        var unreadableCount = 0
        let names = (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []
        for name in names.sorted() {
            guard let segment = Segment(name) else { continue }
            let url = folder.appendingPathComponent(name)
            let parsed = AVURLAsset(url: url, options: [AVURLAssetPreferPreciseDurationAndTimingKey: true])
            guard let source = try? await parsed.loadTracks(withMediaType: .audio).first,
                  let duration = try? await parsed.load(.duration), duration.seconds > 0
            else {
                // Opened and never written: nothing was in it.
                if (size(url) ?? 0) > 8_192 { unreadableCount += 1 }
                continue
            }
            guard let track = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)
            else { throw SoundError.unreadable }
            let range = CMTimeRange(start: .zero, duration: duration)
            try track.insertTimeRange(range, of: source, at: .zero)
            let offset = Double(segment.offset) / 1000
            // A file written live cannot last longer than the time it was
            // written in: when it does, its rate is wrong, and it is brought
            // back to its real length.
            if let end = try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate {
                let realDuration = end.timeIntervalSince(start) - offset
                if realDuration > 10, duration.seconds > realDuration * 1.05 {
                    track.scaleTimeRange(range, toDuration: CMTime(seconds: realDuration, preferredTimescale: 48_000))
                }
            }
            if offset > 0 {
                track.insertEmptyTimeRange(CMTimeRange(start: .zero, duration: CMTime(seconds: offset, preferredTimescale: 48_000)))
            }
        }
        let tracks = composition.tracks(withMediaType: .audio)
        guard !tracks.isEmpty else { throw unreadableCount > 0 ? SoundError.unreadable : SoundError.empty }

        let reader = try AVAssetReader(asset: composition)
        let output = AVAssetReaderAudioMixOutput(audioTracks: tracks, audioSettings: pcm(sampleRate: 24_000, bits: 16))
        // Brought back to its length, a voice finds its pitch again.
        output.audioTimePitchAlgorithm = .varispeed
        reader.add(output)

        // `.m4a` stays the suffix: the writer looks at it.
        let temporary = folder.appendingPathComponent("mixage.m4a")
        try? FileManager.default.removeItem(at: temporary)
        let writer = try AVAssetWriter(outputURL: temporary, fileType: .m4a)
        let input = AVAssetWriterInput(mediaType: .audio, outputSettings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC,
            AVSampleRateKey: 24_000,
            AVNumberOfChannelsKey: 1,
            AVEncoderBitRateKey: 48_000,
        ])
        input.expectsMediaDataInRealTime = false
        writer.add(input)
        guard reader.startReading() else { throw reader.error ?? SoundError.unreadable }
        guard writer.startWriting() else { throw writer.error ?? SoundError.unreadable }
        writer.startSession(atSourceTime: .zero)
        while let sample = output.copyNextSampleBuffer() {
            while !input.isReadyForMoreMediaData {
                guard writer.status == .writing else { throw writer.error ?? SoundError.unreadable }
                try await Task.sleep(for: .milliseconds(5))
            }
            guard input.append(sample) else { throw writer.error ?? SoundError.unreadable }
        }
        guard reader.status == .completed else { throw reader.error ?? SoundError.unreadable }
        input.markAsFinished()
        await writer.finishWriting()
        guard writer.status == .completed else { throw writer.error ?? SoundError.unreadable }
        try? FileManager.default.removeItem(at: target)
        try FileManager.default.moveItem(at: temporary, to: target)
    }

    /// An audio as the speech model reads it: 16 kHz, one channel, 32-bit
    /// float, no header.
    static func forModel(_ audio: URL, towards target: URL) async throws {
        let parsed = AVURLAsset(url: audio)
        guard let track = try await parsed.loadTracks(withMediaType: .audio).first else { throw SoundError.unreadable }
        let reader = try AVAssetReader(asset: parsed)
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: pcm(sampleRate: 16_000, bits: 32))
        reader.add(output)
        guard reader.startReading() else { throw reader.error ?? SoundError.unreadable }
        guard FileManager.default.createFile(atPath: target.path, contents: nil) else { throw SoundError.unreadable }
        let written = try FileHandle(forWritingTo: target)
        defer { try? written.close() }
        while let sample = output.copyNextSampleBuffer() {
            guard let block = CMSampleBufferGetDataBuffer(sample) else { continue }
            try written.write(contentsOf: block.dataBytes())
        }
        guard reader.status == .completed else { throw reader.error ?? SoundError.unreadable }
    }

    private static func pcm(sampleRate: Int, bits: Int) -> [String: Any] {
        [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: sampleRate,
            AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: bits,
            AVLinearPCMIsFloatKey: bits == 32,
            AVLinearPCMIsBigEndianKey: false,
            AVLinearPCMIsNonInterleaved: false,
        ]
    }

    private static func size(_ url: URL) -> Int? {
        try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize
    }
}
