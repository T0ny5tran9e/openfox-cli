package com.openfox.idea

import java.io.File

/** Resolves the `openfox` binary. Pure/testable (no IntelliJ APIs). */
object OpenFoxBinaryResolver {
    data class Resolution(
        val found: Boolean,
        val path: String? = null,
        val actionableMessage: String? = null,
    )

    /**
     * Resolve `binaryName` on PATH. Never throws; returns an actionable message when missing.
     */
    fun resolve(
        binaryName: String = "openfox",
        pathEnv: String? = System.getenv("PATH"),
        isExecutable: (File) -> Boolean = { it.isFile && it.canExecute() },
    ): Resolution {
        val rawPath = pathEnv ?: ""
        val dirs = rawPath.split(File.pathSeparator).filter { it.isNotBlank() }
        for (dir in dirs) {
            val candidate = File(dir, binaryName)
            if (isExecutable(candidate)) {
                return Resolution(found = true, path = candidate.absolutePath)
            }
        }
        return Resolution(
            found = false,
            path = null,
            actionableMessage = actionableMissingBinaryMessage(binaryName),
        )
    }

    fun actionableMissingBinaryMessage(binaryName: String = "openfox"): String =
        "OpenFox binary '$binaryName' was not found on PATH. " +
            "Install openfox or set the OpenFox binary path in settings, then retry. " +
            "No review was run."
}
