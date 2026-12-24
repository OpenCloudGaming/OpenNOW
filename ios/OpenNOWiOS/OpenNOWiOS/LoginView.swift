import AuthenticationServices
import CoreImage.CIFilterBuiltins
import SwiftUI

/// Sign-in (§6.10, `DesktopSignInScreen.qml`): the wallpaper background, the brand lockup and one
/// glass card with the provider, a primary "Sign in with …" and, for NVIDIA, code sign-in.
///
/// Code sign-in shows a QR code only on regular width, where another device can scan the screen.
/// On compact width the same flow is offered as "Sign in on another device" and shows the code
/// and the address to type instead.
struct LoginView: View {
    @Environment(\.openNowTheme) private var theme
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @EnvironmentObject private var store: OpenNOWStore
    @State private var signInTask: Task<Void, Never>?
    @State private var showingProviderChooser = false
    private let qrContext = CIContext()

    private var showsQRCode: Bool { horizontalSizeClass == .regular }

    var body: some View {
        GeometryReader { proxy in
            ZStack {
                OpenNOWScreenBackground(settings: store.settings)
                ScrollView {
                    VStack(alignment: .leading, spacing: 24) {
                        OpenNOWBrandLockup(markHeight: 20, fontSize: 22)
                            .frame(minHeight: 44)
                        Spacer(minLength: 0)
                        card
                            .frame(maxWidth: store.deviceLoginPrompt != nil && showsQRCode ? 620 : 460)
                            .frame(maxWidth: .infinity)
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, OpenNOWSpacing.gutter(horizontalSizeClass))
                    .padding(.vertical, 16)
                    .frame(maxWidth: .infinity, minHeight: proxy.size.height, alignment: .topLeading)
                }
            }
        }
        .sheet(isPresented: $showingProviderChooser) {
            ProviderChooserSheet(
                selectedProviderId: store.settings.selectedProviderIdpId,
                onContinue: { provider in store.selectProvider(provider) }
            )
            .environmentObject(store)
        }
    }

    // MARK: Card

    private var card: some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 10) {
                statusLine
                Text("Your games. Anywhere.")
                    .font(.openNow.sheetTitle)
                    .tracking(OpenNOWTracking.sheetTitle)
                    .foregroundStyle(theme.label)
                    .accessibilityAddTraits(.isHeader)
                Text("Sign in to GeForce NOW to browse your library and start playing.")
                    .font(.openNow.body)
                    .foregroundStyle(theme.textMuted)
            }
            .fixedSize(horizontal: false, vertical: true)

            if let error = store.authError {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.openNow.body)
                    .foregroundStyle(theme.dangerText)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(14)
                    .background(theme.coral.opacity(0.08), in: RoundedRectangle(cornerRadius: OpenNOWRadius.tile, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: OpenNOWRadius.tile, style: .continuous)
                        .strokeBorder(theme.coral.opacity(0.32), lineWidth: 1))
            }

            if let prompt = store.deviceLoginPrompt {
                codeSignIn(prompt)
            } else {
                signInControls
            }
        }
        .padding(24)
        .openNowGlass(radius: OpenNOWRadius.modal, strong: true)
    }

    private enum Status { case idle, waiting, failed }

    private var status: Status {
        if store.isAuthenticating { return .waiting }
        return store.authError == nil ? .idle : .failed
    }

    /// Desktop's state line: a dot and a mono caps label.
    private var statusLine: some View {
        let (label, ink, dot): (LocalizedStringKey, Color, Color) = {
            switch status {
            case .idle: return ("NOT SIGNED IN", theme.textMuted, theme.textMuted)
            case .waiting: return ("WAITING FOR APPROVAL", theme.warningText, theme.ledAmber)
            case .failed: return ("SIGN IN FAILED", theme.dangerText, theme.coral)
            }
        }()
        return HStack(spacing: 8) {
            Circle().fill(dot).frame(width: 8, height: 8).accessibilityHidden(true)
            Text(label)
                .openNowOverline(lineLimit: nil)
                .foregroundStyle(ink)
        }
    }

    // MARK: Signed out

    @ViewBuilder
    private var signInControls: some View {
        VStack(alignment: .leading, spacing: 8) {
            OpenNOWSectionHeader("Provider")
            OpenNOWListRow(title: "Choose Provider", summary: selectedProviderName, systemImage: "network") {
                showingProviderChooser = true
            }
            .background(theme.raised, in: RoundedRectangle(cornerRadius: OpenNOWRadius.card, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: OpenNOWRadius.card, style: .continuous)
                .strokeBorder(theme.seam, lineWidth: 1))
            .disabled(store.isAuthenticating)
        }

        #if os(tvOS)
        if !store.tvAuthLogs.isEmpty {
            DisclosureGroup("Authentication Log") {
                ForEach(Array(store.tvAuthLogs.enumerated()), id: \.offset) { _, line in
                    Text(line)
                        .font(OpenNOWFont.mono(13, bold: false, relativeTo: .footnote))
                        .foregroundStyle(theme.textMuted)
                }
            }
        }
        #else
        if !store.supportsNativeOAuth {
            Label("Sign in is unavailable in this build.", systemImage: "lock.slash")
                .font(.openNow.body)
                .foregroundStyle(theme.textMuted)
        }
        #endif

        VStack(spacing: 10) {
            Button {
                handleSignIn()
            } label: {
                HStack(spacing: 8) {
                    if store.isAuthenticating {
                        ProgressView().tint(theme.faceText)
                    } else {
                        Image(systemName: store.supportsNativeOAuth ? "person.badge.key" : "lock.slash")
                            .accessibilityHidden(true)
                    }
                    Text(store.isAuthenticating ? "Connecting" : "Sign in with \(selectedProviderName)")
                }
                .frame(maxWidth: .infinity)
            }
            .buttonStyle(.openNowPrimary)
            .disabled(store.isAuthenticating || !store.supportsNativeOAuth)

            if selectedProviderIsNVIDIA {
                Button {
                    Haptics.medium()
                    signInTask?.cancel()
                    signInTask = Task { await store.signInWithCode() }
                } label: {
                    Group {
                        if showsQRCode {
                            Label("Sign in with a QR code", systemImage: "qrcode")
                        } else {
                            Label("Sign in on another device", systemImage: "laptopcomputer.and.iphone")
                        }
                    }
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(.openNowSecondary)
                .disabled(store.isAuthenticating)
            }
        }

        if let phase = store.authenticationPhase {
            HStack(spacing: 8) {
                Image(systemName: "hourglass").accessibilityHidden(true)
                Text(phase)
            }
            .font(.openNow.caption)
            .foregroundStyle(theme.textMuted)
            .accessibilityElement(children: .combine)
        }
    }

    // MARK: Code sign-in

    private func codeSignIn(_ prompt: DeviceLoginPrompt) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            OpenNOWSectionHeader("Finish sign-in")
            if showsQRCode {
                // Side by side, except at accessibility sizes, where the instructions need the
                // card's whole width.
                if dynamicTypeSize.isAccessibilitySize {
                    VStack(alignment: .leading, spacing: 16) {
                        qrImage(for: prompt).frame(width: 180, height: 180)
                        codeInstructions(prompt)
                    }
                } else {
                    HStack(alignment: .top, spacing: 24) {
                        qrImage(for: prompt).frame(width: 180, height: 180)
                        codeInstructions(prompt)
                    }
                }
            } else {
                codeInstructions(prompt)
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) {
                    approvalStatus
                    Spacer(minLength: 0)
                    cancelButton
                }
                VStack(alignment: .leading, spacing: 12) {
                    approvalStatus
                    cancelButton.frame(maxWidth: .infinity)
                }
            }
        }
    }

    private var approvalStatus: some View {
        HStack(spacing: 10) {
            ProgressView()
            Text(store.authenticationPhase ?? "Waiting for approval")
                .font(.openNow.body)
                .foregroundStyle(theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }

    private var cancelButton: some View {
        Button { signInTask?.cancel() } label: {
            Text("Cancel").frame(maxWidth: .infinity)
        }
        .buttonStyle(.openNowSecondary)
        .fixedSize(horizontal: true, vertical: false)
    }

    private func handleSignIn() {
        Haptics.medium()
        signInTask?.cancel()
        signInTask = Task { await store.signIn() }
    }

    private var selectedProvider: LoginProvider? {
        store.providers.first(where: { $0.idpId == store.settings.selectedProviderIdpId })
    }

    private var selectedProviderName: String {
        selectedProvider?.displayName ?? "NVIDIA"
    }

    private var selectedProviderIsNVIDIA: Bool {
        (selectedProvider?.code ?? "NVIDIA").uppercased() == "NVIDIA"
    }

    /// The address without its scheme, as desktop shows it, so it can be typed on another device.
    private func displayAddress(_ url: URL) -> String {
        let text = url.absoluteString
        for scheme in ["https://", "http://"] where text.hasPrefix(scheme) {
            return String(text.dropFirst(scheme.count))
        }
        return text
    }

    private func codeInstructions(_ prompt: DeviceLoginPrompt) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(showsQRCode
                 ? "Scan with your phone or open the link, then enter this code."
                 : "On another device, go to this address, then enter this code.")
                .font(.openNow.body)
                .foregroundStyle(theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            Text(prompt.userCode)
                .font(OpenNOWFont.mono(28, relativeTo: .title))
                .foregroundStyle(theme.label)
                .tracking(2)
                .textSelection(.enabled)
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .background(theme.controlTrack, in: RoundedRectangle(cornerRadius: OpenNOWRadius.control, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: OpenNOWRadius.control, style: .continuous)
                    .strokeBorder(theme.seam, lineWidth: 1))
                .accessibilityLabel(Text("Code \(prompt.userCode.map(String.init).joined(separator: " "))"))
            Text(displayAddress(prompt.verificationURL))
                .font(.openNow.monoValue)
                .foregroundStyle(theme.label)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            Link(destination: prompt.verificationURL) {
                Label("Open NVIDIA sign-in", systemImage: "arrow.up.right.square")
            }
            .buttonStyle(.openNowSecondary)
            Text("Keep this screen open while approving sign-in.")
                .font(.openNow.caption)
                .foregroundStyle(theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func qrImage(for prompt: DeviceLoginPrompt) -> some View {
        Group {
            if let image = makeQRCode(prompt.verificationURL.absoluteString) {
                Image(uiImage: image).interpolation(.none).resizable().scaledToFit()
            } else {
                Image(systemName: "qrcode").resizable().scaledToFit()
            }
        }
        .padding(12)
        // A QR code needs dark modules on white in both appearances.
        .background(OpenNOWThemeColor.white.color, in: RoundedRectangle(cornerRadius: OpenNOWRadius.card, style: .continuous))
        .accessibilityLabel("QR code for NVIDIA sign-in")
    }

    private func makeQRCode(_ value: String) -> UIImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(value.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage,
              let image = qrContext.createCGImage(output, from: output.extent) else { return nil }
        return UIImage(cgImage: image)
    }
}

struct ProviderChooserSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openNowTheme) private var theme
    @EnvironmentObject private var store: OpenNOWStore
    let selectedProviderId: String
    let onContinue: (LoginProvider) -> Void
    @State private var choiceId = ""

    private var choices: [LoginProvider] {
        store.providers
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    ForEach(choices) { provider in
                        Button {
                            choiceId = provider.idpId
                        } label: {
                            HStack {
                                Text(provider.displayName)
                                    .foregroundStyle(theme.label)
                                Spacer()
                                if choiceId == provider.idpId {
                                    Image(systemName: "checkmark.circle.fill")
                                        .foregroundStyle(theme.focus)
                                }
                            }
                        }
                    }
                } footer: {
                    OpenNOWFormFooter("Choose the GeForce NOW service that holds your account.")
                }
                .openNowFormRows()
                if store.isRefreshingProviders {
                    Section { ProgressView("Refreshing providers…") }
                        .openNowFormRows()
                } else if store.providerRefreshFailed {
                    Section {
                        Text("Couldn’t refresh providers.")
                            .foregroundStyle(theme.textMuted)
                        Button("Retry") { Task { await store.refreshProviders() } }
                    }
                    .openNowFormRows()
                }
            }
            .openNowFormChrome()
            .navigationTitle("Choose Provider")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Continue") {
                        guard let provider = choices.first(where: { $0.idpId == choiceId }) else { return }
                        onContinue(provider)
                        dismiss()
                    }
                    .disabled(!choices.contains(where: { $0.idpId == choiceId }))
                }
            }
            .task {
                choiceId = selectedProviderId
                await store.refreshProviders()
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }
}

#Preview {
    LoginView()
        .environmentObject(OpenNOWStore())
}
