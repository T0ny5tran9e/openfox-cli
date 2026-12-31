package com.openfox.idea

import com.intellij.openapi.actionSystem.AnAction
import com.intellij.openapi.actionSystem.AnActionEvent
import com.intellij.openapi.ui.Messages
import com.intellij.ui.jcef.JBCefApp
import com.intellij.ui.jcef.JBCefBrowser
import java.awt.BorderLayout
import java.io.File
import javax.swing.JComponent
import javax.swing.JFrame
import javax.swing.JPanel

/**
 * Opens the OpenFox walkthrough by loading the loopback `openfox serve` URL in JCEF.
 * No review logic, no external network, no hosted service.
 */
class OpenFoxWalkthroughAction : AnAction() {
    override fun actionPerformed(e: AnActionEvent) {
        val project = e.project
        val resolution = OpenFoxBinaryResolver.resolve()
        if (!resolution.found) {
            // Actionable notification, never stack-trace dialog.
            if (project != null) {
                OpenFoxNotifier.error(project, resolution.actionableMessage ?: OpenFoxBinaryResolver.actionableMissingBinaryMessage())
            }
            return
        }
        val bin = resolution.path ?: "openfox"
        val root = project?.basePath?.let { File(it) } ?: File(".")

        // Start loopback serve (read-only). argv array, no shell.
        val proc = try {
            ProcessBuilder(listOf(bin, "serve", "--repo", root.absolutePath))
                .directory(root)
                .redirectErrorStream(true)
                .start()
        } catch (ex: Throwable) {
            if (project != null) {
                OpenFoxNotifier.error(project, "Failed to start 'openfox serve': ${ex.message ?: "unknown error"}.")
            }
            return
        }

        // Default loopback URL; openfox serve binds loopback (see serve_cmd.rs). No external network.
        val url = "http://127.0.0.1:8787/"
        if (!JBCefApp.isSupported()) {
            // Fallback: show actionable message with loopback URL (user can open manually).
            if (project != null) {
                OpenFoxNotifier.warn(project, "JCEF not supported. Open the walkthrough manually at $url (loopback only).")
            }
            return
        }

        val browser = JBCefBrowser(url)
        val panel = JPanel(BorderLayout())
        panel.add(browser.component as JComponent, BorderLayout.CENTER)
        val frame = JFrame("OpenFox Walkthrough (loopback)")
        frame.defaultCloseOperation = JFrame.DISPOSE_ON_CLOSE
        frame.setSize(1200, 800)
        frame.setLocationRelativeTo(null)
        frame.contentPane = panel
        frame.isVisible = true

        // Ensure the serve process is terminated when window closes.
        frame.addWindowListener(object : java.awt.event.WindowAdapter() {
            override fun windowClosed(e: java.awt.event.WindowEvent?) {
                proc.destroy()
            }
        })
    }
}
