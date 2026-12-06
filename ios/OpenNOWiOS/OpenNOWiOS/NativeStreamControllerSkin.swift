import SwiftUI

#if os(iOS) && canImport(WebRTC)
#if canImport(FoundationModels)
import FoundationModels
#endif

enum NativeStreamControllerPart: Equatable {
    case cap, shoulder, direction, stickTrack
}

struct NativeStreamControllerSkin: Equatable {
    let style: TouchControllerStyle
    let tint: TouchControllerTint
    let fillOpacity: Double
    let knobScale: Double
    let showsLabels: Bool

    init(settings: TouchSettings) {
        style = settings.controllerSkin
        tint = settings.skinTint
        fillOpacity = settings.buttonFillOpacity
        knobScale = settings.stickKnobScale
        showsLabels = settings.showsButtonLabels
    }

    var accent: Color {
        switch tint {
        case .white: return .white
        case .cyan: return Color(hex: 0x42C9FF)
        case .green: return Color(hex: 0x7CF1B1)
        case .magenta: return Color(hex: 0xFF5CBE)
        case .violet: return Color(hex: 0xA685FF)
        case .red: return Color(hex: 0xFF5252)
        case .skinDefault:
            switch style {
            case .neon: return Color(hex: 0x42C9FF)
            case .frost: return Color(hex: 0xDFF1FF)
            case .retro: return Color(hex: 0xA685FF)
            case .arcade: return Color(hex: 0xFF4D5E)
            default: return .white
            }
        }
    }

    func shape(for part: NativeStreamControllerPart) -> NativeStreamControllerShape {
        switch (style, part) {
        case (.neon, .direction): return .polygon(4)
        case (.neon, _): return .polygon(6)
        case (.retro, .stickTrack): return .polygon(8)
        case (.retro, _): return .rounded(0.14)
        case (.frost, .cap), (.frost, .shoulder): return .rounded(0.30)
        case (.contrast, .direction), (.contrast, .shoulder): return .rounded(0.12)
        case (_, .shoulder): return .capsule
        default: return .circle
        }
    }

    func capFill(pressed: Bool) -> AnyShapeStyle {
        switch style {
        case .solid:
            if tint == .skinDefault { return AnyShapeStyle(.ultraThinMaterial) }
            return AnyShapeStyle(accent.opacity(pressed ? 0.42 : 0.18))
        case .outline: return AnyShapeStyle(Color.black.opacity(pressed ? 0.35 : 0.12))
        case .neon: return AnyShapeStyle(pressed ? accent.opacity(0.42) : .black.opacity(0.48))
        case .frost: return AnyShapeStyle(accent.opacity(pressed ? 0.38 : 0.20))
        case .contrast: return AnyShapeStyle(pressed ? .white : .black.opacity(0.93))
        case .retro, .arcade: return AnyShapeStyle(accent.opacity(pressed ? 1 : 0.82))
        }
    }

    func capGlyph(pressed: Bool, fallback: Color) -> Color {
        switch style {
        case .contrast: return pressed ? .black : .white
        case .retro, .arcade: return fillOpacity >= 0.55 ? .black : .white
        case .solid, .outline: return tint == .skinDefault ? fallback : accent
        case .neon: return pressed ? .white : accent
        case .frost: return .white
        }
    }

    func capBorder(pressed: Bool, fallback: Color) -> Color {
        switch style {
        case .solid, .outline:
            let color = tint == .skinDefault ? fallback : accent
            return color.opacity(pressed ? 0.92 : style == .outline ? 0.65 : 0.32)
        case .neon: return accent.opacity(pressed ? 1 : 0.85)
        case .frost: return accent.opacity(pressed ? 0.75 : 0.50)
        case .contrast, .arcade: return Color.white.opacity(pressed ? 1 : 0.88)
        case .retro: return Color.black.opacity(pressed ? 0.75 : 0.55)
        }
    }

    var capBorderWidth: CGFloat {
        switch style {
        case .neon, .contrast, .arcade, .retro: return 2
        default: return 1
        }
    }

    var hasCapRim: Bool { style == .arcade || style == .contrast }

    var trackFill: AnyShapeStyle {
        switch style {
        case .solid where tint == .skinDefault: return AnyShapeStyle(.ultraThinMaterial)
        case .outline, .neon: return AnyShapeStyle(Color.black.opacity(0.18))
        case .frost: return AnyShapeStyle(accent.opacity(0.18))
        case .contrast: return AnyShapeStyle(Color.black.opacity(0.88))
        default: return AnyShapeStyle(accent.opacity(0.20))
        }
    }

    var trackBorder: Color { accent.opacity(style == .contrast ? 0.9 : style == .solid ? 0.25 : 0.55) }
    var knobFill: Color { accent.opacity(style == .outline ? 0.24 : style == .solid ? 0.32 : 0.82) }
    var hasStickNotches: Bool { style == .outline || style == .neon }
}

extension EnvironmentValues {
    var touchControllerSkin: NativeStreamControllerSkin {
        get { self[NativeStreamControllerSkinKey.self] }
        set { self[NativeStreamControllerSkinKey.self] = newValue }
    }
}

private struct NativeStreamControllerSkinKey: EnvironmentKey {
    static let defaultValue = NativeStreamControllerSkin(settings: .default)
}

/// The skin only changes painting. All existing touch targets and input mappings stay in place.
enum NativeStreamControllerShape: Shape {
    case circle, capsule, rounded(CGFloat), polygon(Int)

    func path(in rect: CGRect) -> Path {
        switch self {
        case .circle: return Circle().path(in: rect)
        case .capsule: return Capsule().path(in: rect)
        case let .rounded(fraction):
            return RoundedRectangle(cornerRadius: min(rect.width, rect.height) * fraction).path(in: rect)
        case let .polygon(sides):
            let start: Double = sides == 6 ? .pi / 6 : -.pi / 2
            let offset: Double = sides == 8 ? .pi / 8 : 0
            let points = (0..<sides).map { index in
                let angle = start + offset + Double(index) * 2 * .pi / Double(sides)
                return CGPoint(x: rect.midX + cos(angle) * rect.width / 2,
                               y: rect.midY + sin(angle) * rect.height / 2)
            }
            return Path { path in
                path.addLines(points)
                path.closeSubpath()
            }
        }
    }
}

struct NativeStreamControllerCapArtwork: View {
    @Environment(\.touchControllerSkin) private var skin
    let label: String
    var systemImage: String? = nil
    var part: NativeStreamControllerPart = .cap
    var pressed = false
    var fallbackTint: Color = .white

    var body: some View {
        let shape = skin.shape(for: part)
        ZStack {
            shape.fill(skin.capFill(pressed: pressed)).opacity(skin.fillOpacity)
            shape.stroke(skin.capBorder(pressed: pressed, fallback: fallbackTint),
                         lineWidth: pressed ? max(2, skin.capBorderWidth) : skin.capBorderWidth)
            if skin.hasCapRim, part == .cap {
                shape.stroke(Color.white.opacity(0.25), lineWidth: 1).scaleEffect(0.77)
            }
            if skin.showsLabels || part == .direction {
                Group {
                    if let systemImage { Image(systemName: systemImage) }
                    else { Text(label) }
                }
                .font(.system(.caption, design: skin.style == .retro ? .monospaced : .default, weight: .bold))
                .foregroundStyle(skin.capGlyph(pressed: pressed, fallback: fallbackTint))
                .lineLimit(1)
                .minimumScaleFactor(0.65)
            }
        }
    }
}

struct NativeStreamControllerStickTrack: View {
    @Environment(\.touchControllerSkin) private var skin

    var body: some View {
        let shape = skin.shape(for: .stickTrack)
        shape.fill(skin.trackFill)
            .overlay {
                shape.stroke(skin.trackBorder, style: StrokeStyle(
                    lineWidth: skin.style == .contrast ? 2 : 1.25, dash: skin.hasStickNotches ? [5, 3] : []
                ))
            }
    }
}

struct NativeStreamControllerSkinPreview: View {
    let settings: TouchSettings

    var body: some View {
        let skin = NativeStreamControllerSkin(settings: settings)
        HStack(spacing: 14) {
            NativeStreamControllerStickTrack()
                .frame(width: 44, height: 44)
                .overlay {
                    Circle().fill(skin.knobFill)
                        .frame(width: 20 * skin.knobScale, height: 20 * skin.knobScale)
                }
            NativeStreamControllerCapArtwork(label: "D-pad up", systemImage: "chevron.up", part: .direction)
                .frame(width: 32, height: 32)
            NativeStreamControllerCapArtwork(label: "A")
                .frame(width: 34, height: 34)
            NativeStreamControllerCapArtwork(label: "LB", part: .shoulder)
                .frame(width: 42, height: 26)
        }
        .environment(\.touchControllerSkin, skin)
        .frame(maxWidth: .infinity, minHeight: 68)
        .padding(.horizontal, 8)
        .background(Color(hex: 0x181B23), in: RoundedRectangle(cornerRadius: 12))
        .accessibilityHidden(true)
    }
}

struct NativeStreamControllerAppearanceSettings: View {
    @Binding var settings: TouchSettings
    @State private var showingSuggestion = false

    var body: some View {
        Section("Appearance") {
            NativeStreamControllerSkinPreview(settings: settings)
            Picker("Skin", selection: $settings.controllerSkin) {
                ForEach(TouchControllerStyle.allCases) { style in
                    Text(LocalizedStringKey(style.label)).tag(style)
                }
            }
            Picker("Tint", selection: $settings.skinTint) {
                ForEach(TouchControllerTint.allCases) { tint in
                    Text(LocalizedStringKey(tint.label)).tag(tint)
                }
            }
            Toggle("Button Labels", isOn: $settings.showsButtonLabels)
            Slider(value: $settings.buttonFillOpacity, in: 0...1, step: 0.05) {
                Text("Button Fill")
            }
            .accessibilityValue(settings.buttonFillOpacity.formatted(.percent))
            Slider(value: $settings.stickKnobScale, in: 0.65...1.4, step: 0.05) {
                Text("Stick Knob Size")
            }
            .accessibilityValue(settings.stickKnobScale.formatted(.percent))

            #if canImport(FoundationModels)
            if #available(iOS 26.0, *), NativeStreamControllerSkinSuggestion.isAvailable {
                Button {
                    showingSuggestion = true
                } label: {
                    Label("Describe a Style", systemImage: "sparkles")
                }
                .sheet(isPresented: $showingSuggestion) {
                    NativeStreamControllerSkinSuggestion(settings: $settings)
                }
            }
            #endif
        }
    }
}

#if canImport(FoundationModels)
@available(iOS 26.0, *)
@Generable
private struct NativeStreamGeneratedControllerSkin {
    @Guide(description: "Skin identifier", .anyOf(["solid", "outline", "neon", "frost", "contrast", "retro", "arcade"]))
    var skin: String
    @Guide(description: "Accent color identifier", .anyOf(["skinDefault", "white", "cyan", "green", "magenta", "violet", "red"]))
    var tint: String
    @Guide(description: "Keep button labels unless the user asks to hide them")
    var showsLabels: Bool

    func applying(to settings: TouchSettings) -> TouchSettings? {
        guard let skin = TouchControllerStyle(rawValue: skin), let tint = TouchControllerTint(rawValue: tint) else { return nil }
        var result = settings
        result.controllerSkin = skin
        result.skinTint = tint
        result.showsButtonLabels = showsLabels
        return result
    }
}

@available(iOS 26.0, *)
struct NativeStreamControllerSkinSuggestion: View {
    @Environment(\.dismiss) private var dismiss
    @Binding var settings: TouchSettings
    @State private var description = ""
    @State private var request: String?
    @State private var suggestion: TouchSettings?
    @State private var generationFailed = false

    static var isAvailable: Bool { SystemLanguageModel.default.isAvailable }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("High contrast cyan controls", text: $description, axis: .vertical)
                        .accessibilityLabel("Describe your controller style")
                        .lineLimit(2...4)
                    Button("Suggest Style") {
                        suggestion = nil
                        generationFailed = false
                        request = String(description.trimmingCharacters(in: .whitespacesAndNewlines).prefix(300))
                    }
                    .disabled(description.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || request != nil)
                } footer: {
                    Text("Apple Intelligence runs on this device.")
                }
                if request != nil {
                    ProgressView("Suggesting Style")
                } else if let suggestion {
                    Section("Preview") {
                        NativeStreamControllerSkinPreview(settings: suggestion)
                        LabeledContent("Skin", value: suggestion.controllerSkin.label)
                        LabeledContent("Tint", value: suggestion.skinTint.label)
                        LabeledContent("Button Labels", value: suggestion.showsButtonLabels ? "On" : "Off")
                    }
                } else if generationFailed {
                    Text("Couldn’t suggest a style. Try a shorter description.")
                        .foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Describe a Style")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Apply") {
                        guard let suggestion else { return }
                        var next = settings
                        next.controllerSkin = suggestion.controllerSkin
                        next.skinTint = suggestion.skinTint
                        next.showsButtonLabels = suggestion.showsButtonLabels
                        settings = next
                        dismiss()
                    }
                    .disabled(suggestion == nil)
                }
            }
        }
        .task(id: request) {
            guard let request else { return }
            defer { if !Task.isCancelled { self.request = nil } }
            do {
                let session = LanguageModelSession(model: SystemLanguageModel.default, instructions: """
                    Choose a virtual game controller style that fits the user's request. Choose one built-in skin and
                    tint. Solid is classic. Outline is minimal. Neon has angular shapes. Frost is soft with rounded
                    caps. Contrast has high-visibility caps. Retro is blocky. Arcade has round rims.
                    """)
                let response = try await session.respond(to: request, generating: NativeStreamGeneratedControllerSkin.self)
                try Task.checkCancellation()
                suggestion = response.content.applying(to: settings)
                generationFailed = suggestion == nil
            } catch {
                if !Task.isCancelled { generationFailed = true }
            }
        }
    }
}
#endif
#endif
