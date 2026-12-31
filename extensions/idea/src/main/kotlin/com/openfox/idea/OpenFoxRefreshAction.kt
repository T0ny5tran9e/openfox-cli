package com.openfox.idea

import com.intellij.openapi.actionSystem.AnAction
import com.intellij.openapi.actionSystem.AnActionEvent

/** Manual refresh action. Thin: delegates to service/process manager. */
class OpenFoxRefreshAction : AnAction() {
    override fun actionPerformed(e: AnActionEvent) {
        val project = e.project ?: return
        val service = OpenFoxService.getInstance(project)
        val findings = try {
            service.refreshFindings()
        } catch (ex: Throwable) {
            // Never stack-trace dialog; actionable notification.
            OpenFoxNotifier.error(project, "OpenFox refresh failed: ${ex.message ?: "unknown error"}. Check binary/path and IDE log.")
            return
        }
        OpenFoxNotifier.info(project, "OpenFox: ${findings.size} finding(s) loaded (demoted excluded).")
    }
}
