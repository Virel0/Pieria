import AVFoundation
import VideoToolbox

// Re-encodes an HLG movie with Apple's HEVC encoder, asking VideoToolbox to insert HDR
// metadata, which for HLG is Dolby Vision profile 8.4, and writes it with Apple's muxer.
// make.sh builds and runs it where Swift and AVFoundation are installed: dolby-vision in.mov
// out.mov
let args = CommandLine.arguments
let asset = AVURLAsset(url: URL(fileURLWithPath: args[1]))
let track = try await asset.loadTracks(withMediaType: .video)[0]
let size = try await track.load(.naturalSize)
let reader = try AVAssetReader(asset: asset)
let out = AVAssetReaderTrackOutput(track: track, outputSettings: [
    kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange])
reader.add(out)
let url = URL(fileURLWithPath: args[2])
try? FileManager.default.removeItem(at: url)
let writer = try AVAssetWriter(outputURL: url, fileType: args[2].hasSuffix(".mp4") ? .mp4 : .mov)
let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
    AVVideoCodecKey: AVVideoCodecType.hevc,
    AVVideoWidthKey: Int(size.width), AVVideoHeightKey: Int(size.height),
    AVVideoColorPropertiesKey: [
        AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_2020,
        AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_2100_HLG,
        AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_2020],
    AVVideoCompressionPropertiesKey: [
        AVVideoProfileLevelKey: kVTProfileLevel_HEVC_Main10_AutoLevel as String,
        kVTCompressionPropertyKey_HDRMetadataInsertionMode as String: kVTHDRMetadataInsertionMode_Auto as String]])
input.expectsMediaDataInRealTime = false
writer.add(input)
reader.startReading()
writer.startWriting()
writer.startSession(atSourceTime: .zero)
while let sample = out.copyNextSampleBuffer() {
    while !input.isReadyForMoreMediaData { try await Task.sleep(nanoseconds: 1_000_000) }
    input.append(sample)
}
input.markAsFinished()
await writer.finishWriting()
if writer.status != .completed { fatalError("writing failed") }
