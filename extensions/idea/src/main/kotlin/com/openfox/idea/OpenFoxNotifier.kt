package com.openfox.idea

import com.intellij.notification.NotificationGroupManager
import com.intellij.notification.NotificationType
import com.intellij.openapi.project.Project

/**
 * Thin notification helper. No review logic.
 * Shows actionable messages (never stack-trace dialogs).
 */
object OpenFoxNotifier {
    const val GROUP_ID = "OpenFox"

    fun error(project: Project?, message: String) {
        notify(project, message, NotificationType.ERROR)
    }

    fun info(project: Project?, message: String) {
        notify(project, message, NotificationType.INFORMATION)
    }

    fun warn(project: Project?, message: String) {
        notify(project, message, NotificationType.WARNING)
    }

    private fun notify(project: Project?, message: String, type: NotificationType) {
        NotificationGroupManager.getInstance()
            .getNotificationGroup(GROUP_ID)
            .createNotification("OpenFox", message, type)
            .notify(project)
    }
}
