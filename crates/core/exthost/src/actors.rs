//! The function groups ("actors") of the two sides and their numbers on the wire.
//!
//! VS Code numbers them by their order in `extHost.protocol.ts`, the editor's first, from 1. The
//! order changes between versions, so this list belongs to [`VERSION`] alone: the extension host
//! that runs must be of that version.

/// The VS Code version the numbers, and the extension host, are of.
pub const VERSION: &str = "1.143.0";

/// The editor's side (`MainContext`): what extensions call.
const MAIN: [&str; 87] = [
    "MainThreadAuthentication",
    "MainThreadBulkEdits",
    "MainThreadLanguageModels",
    "MainThreadEmbeddings",
    "MainThreadChatAgents2",
    "MainThreadCodeMapper",
    "MainThreadLanguageModelTools",
    "MainThreadGitExtension",
    "MainThreadClipboard",
    "MainThreadCommands",
    "MainThreadComments",
    "MainThreadConfiguration",
    "MainThreadConsole",
    "MainThreadDebugService",
    "MainThreadDecorations",
    "MainThreadDiagnostics",
    "MainThreadDialogs",
    "MainThreadDocuments",
    "MainThreadDocumentContentProviders",
    "MainThreadTextEditors",
    "MainThreadEditorInsets",
    "MainThreadEditorTabs",
    "MainThreadErrors",
    "MainThreadTreeViews",
    "MainThreadDownloadService",
    "MainThreadLanguageFeatures",
    "MainThreadLanguages",
    "MainThreadLogger",
    "MainThreadMessageService",
    "MainThreadOutputService",
    "MainThreadProgress",
    "MainThreadQuickDiff",
    "MainThreadAgentEditorComments",
    "MainThreadDocumentDiff",
    "MainThreadQuickOpen",
    "MainThreadStatusBar",
    "MainThreadSecretState",
    "MainThreadStorage",
    "MainThreadSpeech",
    "MainThreadTelemetry",
    "MainThreadMeteredConnection",
    "MainThreadTerminalService",
    "MainThreadTerminalShellIntegration",
    "MainThreadWebviews",
    "MainThreadWebviewPanels",
    "MainThreadWebviewViews",
    "MainThreadCustomEditors",
    "MainThreadUrls",
    "MainThreadUriOpeners",
    "MainThreadProfileContentHandlers",
    "MainThreadWorkspace",
    "MainThreadFileSystem",
    "MainThreadFileSystemEventService",
    "MainThreadExtensionService",
    "MainThreadSCM",
    "MainThreadSearch",
    "MainThreadShare",
    "MainThreadTask",
    "MainThreadWindow",
    "MainThreadPower",
    "MainThreadLabelService",
    "MainThreadNotebook",
    "MainThreadNotebookDocuments",
    "MainThreadNotebookEditors",
    "MainThreadNotebookKernels",
    "MainThreadNotebookRenderers",
    "MainThreadInteractive",
    "MainThreadTheming",
    "MainThreadTunnelService",
    "MainThreadManagedSockets",
    "MainThreadBrowserTunnelProxy",
    "MainThreadTimeline",
    "MainThreadTesting",
    "MainThreadLocalization",
    "MainThreadMcp",
    "MainThreadAiRelatedInformation",
    "MainThreadAiEmbeddingVector",
    "MainThreadChatStatus",
    "MainThreadChatQuota",
    "MainThreadChatInputNotification",
    "MainThreadAiSettingsSearch",
    "MainThreadDataChannels",
    "MainThreadChatSessions",
    "MainThreadChatOutputRenderer",
    "MainThreadChatContext",
    "MainThreadChatDebug",
    "MainThreadBrowsers",
];

/// The extension host's side (`ExtHostContext`): what the editor calls.
const HOST: [&str; 81] = [
    "ExtHostCodeMapper",
    "ExtHostCommands",
    "ExtHostConfiguration",
    "ExtHostDiagnostics",
    "ExtHostDebugService",
    "ExtHostDecorations",
    "ExtHostDocumentsAndEditors",
    "ExtHostDocuments",
    "ExtHostDocumentContentProviders",
    "ExtHostDocumentSaveParticipant",
    "ExtHostEditors",
    "ExtHostTreeViews",
    "ExtHostFileSystem",
    "ExtHostFileSystemInfo",
    "ExtHostFileSystemEventService",
    "ExtHostLanguages",
    "ExtHostLanguageFeatures",
    "ExtHostQuickOpen",
    "ExtHostQuickDiff",
    "ExtHostAgentEditorComments",
    "ExtHostStatusBar",
    "ExtHostShare",
    "ExtHostExtensionService",
    "ExtHostLogLevelServiceShape",
    "ExtHostTerminalService",
    "ExtHostTerminalShellIntegration",
    "ExtHostSCM",
    "ExtHostSearch",
    "ExtHostTask",
    "ExtHostWorkspace",
    "ExtHostWindow",
    "ExtHostPower",
    "ExtHostWebviews",
    "ExtHostWebviewPanels",
    "ExtHostCustomEditors",
    "ExtHostWebviewViews",
    "ExtHostEditorInsets",
    "ExtHostEditorTabs",
    "ExtHostProgress",
    "ExtHostComments",
    "ExtHostSecretState",
    "ExtHostStorage",
    "ExtHostUrls",
    "ExtHostUriOpeners",
    "ExtHostChatOutputRenderer",
    "ExtHostProfileContentHandlers",
    "ExtHostOutputService",
    "ExtHostLabelService",
    "ExtHostNotebook",
    "ExtHostNotebookDocuments",
    "ExtHostNotebookEditors",
    "ExtHostNotebookKernels",
    "ExtHostNotebookRenderers",
    "ExtHostNotebookDocumentSaveParticipant",
    "ExtHostInteractive",
    "ExtHostChatAgents2",
    "ExtHostLanguageModelTools",
    "ExtHostChatProvider",
    "ExtHostChatContext",
    "ExtHostChatDebug",
    "ExtHostSpeech",
    "ExtHostEmbeddings",
    "ExtHostAiRelatedInformation",
    "ExtHostAiEmbeddingVector",
    "ExtHostAiSettingsSearch",
    "ExtHostTheming",
    "ExtHostTunnelService",
    "ExtHostManagedSockets",
    "ExtHostBrowserTunnelProxy",
    "ExtHostAuthentication",
    "ExtHostTimeline",
    "ExtHostTesting",
    "ExtHostTelemetry",
    "ExtHostMeteredConnection",
    "ExtHostLocalization",
    "ExtHostMcp",
    "ExtHostDataChannels",
    "ExtHostChatSessions",
    "ExtHostChatQuota",
    "ExtHostGitExtension",
    "ExtHostBrowsers",
];

/// The number of the extension host's group `name`.
pub fn host_actor(name: &str) -> Option<u8> {
    let at = HOST.iter().position(|n| *n == name)?;
    u8::try_from(MAIN.len() + at + 1).ok()
}

/// The name of the editor's group `id`.
pub fn main_actor(id: u8) -> Option<&'static str> {
    MAIN.get(usize::from(id).checked_sub(1)?).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_follow_the_order_of_the_protocol_file() {
        assert_eq!(main_actor(0), None);
        assert_eq!(main_actor(1), Some("MainThreadAuthentication"));
        assert_eq!(main_actor(MAIN.len() as u8), MAIN.last().copied());
        assert_eq!(main_actor(MAIN.len() as u8 + 1), None, "the host's own");
        assert_eq!(host_actor("ExtHostCodeMapper"), Some(MAIN.len() as u8 + 1));
        assert_eq!(host_actor("MainThreadCommands"), None);
        assert!(MAIN.len() + HOST.len() <= 255, "a number is one byte");
    }
}
