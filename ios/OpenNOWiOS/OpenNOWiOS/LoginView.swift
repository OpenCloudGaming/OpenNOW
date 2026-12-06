import AuthenticationServices
import CoreImage.CIFilterBuiltins
import SwiftUI

struct LoginView: View {
    @EnvironmentObject private var store: OpenNOWStore
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var signInTask: Task<Void, Never>?
    @State private var showingProviderChooser = false
    private static let qrContext = CIContext()

    var body: some View {
        NavigationStack {
            List {
                Section {
                    HStack(spacing: 14) {
                        BrandLogoView(size: 56)
                            .accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 3) {
                            Text("OpenNOW").font(.title2.bold())
                            Text("GeForce NOW")
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(.vertical, 8)
                    .listRowBackground(Color.clear)
                }

                if let error = store.authError {
                    Section {
                        Label(error, systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(.red)
                    }
                }

                if let prompt = store.deviceLoginPrompt {
                    Section("Finish sign-in") {
                        ViewThatFits(in: .horizontal) {
                            if !dynamicTypeSize.isAccessibilitySize {
                                HStack(alignment: .center, spacing: 24) {
                                    qrImage(for: prompt).frame(width: 180, height: 180)
                                    codeInstructions(prompt)
                                }
                            }
                            VStack(alignment: .leading, spacing: 16) {
                                qrImage(for: prompt).frame(width: 180, height: 180)
                                codeInstructions(prompt)
                            }
                        }
                        .padding(.vertical, 12)
                        signInProgress(fallback: "Waiting for approval")
                        Button("Cancel", role: .cancel) { signInTask?.cancel() }
                    }
                } else {
                    signInSection
                }
            }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .navigationTitle("Sign In")
            .navigationBarTitleDisplayMode(.inline)
            .background {
                RadialGradient(colors: [brandAccent.opacity(0.13), .clear], center: .topLeading,
                    startRadius: 20, endRadius: 520).ignoresSafeArea()
            }
            .sheet(isPresented: $showingProviderChooser) {
                ProviderChooserSheet(
                    selectedProviderId: store.settings.selectedProviderIdpId,
                    onContinue: { provider in store.selectProvider(provider) }
                )
                .environmentObject(store)
            }
        }
    }

    private var signInSection: some View {
        Section {
            Button {
                showingProviderChooser = true
            } label: {
                LabeledContent {
                    HStack(spacing: 8) {
                        Text(selectedProviderName)
                            .foregroundStyle(.secondary)
                        Image(systemName: "chevron.right")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.tertiary)
                            .accessibilityHidden(true)
                    }
                } label: {
                    Label("Provider", systemImage: "network")
                }
            }
            .disabled(store.isAuthenticating)
            .accessibilityLabel("Choose Provider")
            .accessibilityValue(selectedProviderName)

            #if os(tvOS)
            if !store.tvAuthLogs.isEmpty {
                DisclosureGroup("Authentication Log") {
                    ForEach(Array(store.tvAuthLogs.enumerated()), id: \.offset) { _, line in
                        Text(line)
                            .font(.footnote.monospaced())
                            .foregroundStyle(.secondary)
                    }
                }
            }
            #else
            if !store.supportsNativeOAuth {
                Label("Sign in is unavailable in this build.", systemImage: "lock.slash")
                    .foregroundStyle(.secondary)
            }
            #endif

            if store.isAuthenticating {
                signInProgress(fallback: "Connecting")
            } else {
                Button(action: handleSignIn) {
                    Label("Sign In with \(selectedProviderName)",
                          systemImage: store.supportsNativeOAuth ? "person.badge.key" : "lock.slash")
                }
                .disabled(!store.supportsNativeOAuth)
            }

            if (selectedProvider?.code ?? "NVIDIA").uppercased() == "NVIDIA" {
                Button {
                    Haptics.medium()
                    signInTask?.cancel()
                    signInTask = Task { await store.signInWithCode() }
                } label: {
                    Label("Sign In with a QR Code", systemImage: "qrcode")
                }
                .disabled(store.isAuthenticating)
            }
        }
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

    private func signInProgress(fallback: String.LocalizationValue) -> some View {
        HStack(spacing: 10) {
            ProgressView()
                .accessibilityHidden(true)
            Text(store.authenticationPhase ?? String(localized: fallback))
                .foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
    }

    private func codeInstructions(_ prompt: DeviceLoginPrompt) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Scan or enter this code.")
                .font(.subheadline).foregroundStyle(.secondary)
            Text(prompt.userCode)
                .font(.title.monospaced().bold())
                .textSelection(.enabled)
                .accessibilityLabel("Sign-in code")
                .accessibilityValue(Text(prompt.userCode).speechSpellsOutCharacters())
            Link(destination: prompt.verificationURL) {
                Label("Open NVIDIA sign-in", systemImage: "arrow.up.right.square")
            }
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
        .background(.white, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .accessibilityLabel("QR code for NVIDIA sign-in")
    }

    private func makeQRCode(_ value: String) -> UIImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(value.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage,
              let image = Self.qrContext.createCGImage(output, from: output.extent) else { return nil }
        return UIImage(cgImage: image)
    }
}

struct ProviderChooserSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var store: OpenNOWStore
    let confirmationTitle: LocalizedStringKey
    let onContinue: (LoginProvider) -> Void
    @State private var choiceId: String

    init(selectedProviderId: String, confirmationTitle: LocalizedStringKey = "Done",
         onContinue: @escaping (LoginProvider) -> Void) {
        _choiceId = State(initialValue: selectedProviderId)
        self.confirmationTitle = confirmationTitle
        self.onContinue = onContinue
    }

    private var selectedChoice: LoginProvider? {
        store.providers.first { $0.idpId == choiceId }
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    ForEach(store.providers) { provider in
                        let isSelected = choiceId == provider.idpId
                        Button {
                            choiceId = provider.idpId
                        } label: {
                            HStack {
                                Text(provider.displayName)
                                    .foregroundStyle(.primary)
                                Spacer()
                                if isSelected {
                                    Image(systemName: "checkmark.circle.fill")
                                        .foregroundStyle(.tint)
                                        .accessibilityHidden(true)
                                }
                            }
                        }
                        .accessibilityAddTraits(isSelected ? .isSelected : [])
                    }
                }
                if store.isRefreshingProviders {
                    Section { ProgressView("Refreshing providers…") }
                } else if store.providerRefreshFailed {
                    Section {
                        Text("Couldn’t refresh providers.")
                            .foregroundStyle(.secondary)
                        Button("Retry") { Task { await store.refreshProviders() } }
                    }
                }
            }
            .navigationTitle("Choose Provider")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(confirmationTitle) {
                        guard let provider = selectedChoice else { return }
                        onContinue(provider)
                        dismiss()
                    }
                    .disabled(selectedChoice == nil)
                }
            }
            .task { await store.refreshProviders() }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }
}

#Preview {
    LoginView()
        .environmentObject(OpenNOWStore())
}
