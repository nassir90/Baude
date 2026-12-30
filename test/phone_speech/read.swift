// The words in a picture, by macOS's own Vision, one line each: what a person sees drawn, where a reader's text can't tell.
import Foundation
import Vision
let url = URL(fileURLWithPath: CommandLine.arguments[1])
let ask = VNRecognizeTextRequest()
ask.recognitionLevel = .accurate
ask.usesLanguageCorrection = false
try VNImageRequestHandler(url: url).perform([ask])
for r in ask.results ?? [] { if let t = r.topCandidates(1).first { print(t.string) } }
