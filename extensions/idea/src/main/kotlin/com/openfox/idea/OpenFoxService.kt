package com.openfox.idea

import com.intellij.openapi.components.Service
import com.intellij.openapi.diagnostic.Logger
import com.intellij.openapi.project.Project
import java.io.File

/**
 * Project-level service: resolves binary and exposes thin process/run helpers.
 * No review logic; no network beyond loopback serve URL opened by action.
 */
@Service(Service.Level.PROJECT)
class OpenFoxService(private val project: Project) {
    private val log = Logger.getInstance(OpenFoxService::class.java)

    @Volatile
    var lastFindings: List<OpenFoxFinding> = emptyList()
        private set

    fun refreshFindings(): List<OpenFoxFinding> {
        val resolution = OpenFoxBinaryResolver.resolve()
        if (!resolution.found) {
            OpenFoxNotifier.error(project, resolution.actionableMessage ?: OpenFoxBinaryResolver.actionableMissingBinaryMessage())
            return emptyList()
        }
        val bin = resolution.path ?: "openfox"
        val root = project.basePath?.let { File(it) } ?: File(".")
        // Thin client: ask openfox mcp for graph/query context is possible; for findings we
        // prefer `openfox review --json` as the VS Code thin client does. No review logic here.
        val proc = ProcessBuilder(listOf(bin, "review", "--json", "--repo", root.absolutePath))
            .directory(root)
            .redirectErrorStream(false)
            .start()
        val stdout = proc.inputStream.bufferedReader().readText()
        val stderr = proc.errorStream.bufferedReader().readText()
        val exit = proc.waitFor()
        if (exit != 0) {
            log.warn("openfox review --json exited $exit: $stderr")
            OpenFoxNotifier.warn(project, "OpenFox review exited $exit. See IDE log for details.")
            return emptyList()
        }
        val findings = parseFindings(stdout)
        // Map/filter here only for presentation (demoted excluded, range normalized).
        lastFindings = findings
        return FindingAnnotationMapper.mapAll(findings).map { it.finding }
    }

    /**
     * Minimal JSON parsing without adding review logic. Extracts finding objects from known shapes.
     * This is intentionally small/defensive; unknown shapes yield empty list.
     */
    internal fun parseFindings(json: String): List<OpenFoxFinding> {
        return try {
            val root = com.google.gson.JsonParser.parseString(json).asJsonObject
            val arr = when {
                root.has("findings") && root.get("findings").isJsonArray -> root.getAsJsonArray("findings")
                root.has("review") && root.getAsJsonObject("review").has("findings") ->
                    root.getAsJsonObject("review").getAsJsonArray("findings")
                else -> return emptyList()
            }
            arr.mapNotNull { el ->
                if (!el.isJsonObject) return@mapNotNull null
                val o = el.asJsonObject
                fun str(name: String): String = if (o.has(name) && !o.get(name).isJsonNull) o.get(name).asString else ""
                fun int(name: String, d: Int): Int = if (o.has(name) && !o.get(name).isJsonNull) o.get(name).asInt else d
                fun bool(name: String): Boolean = if (o.has(name) && !o.get(name).isJsonNull) o.get(name).asBoolean else false
                OpenFoxFinding(
                    id = str("id"),
                    severity = str("severity").ifBlank { "info" },
                    category = str("category").ifBlank { "other" },
                    title = str("title"),
                    message = str("message").ifBlank { str("body") },
                    file = str("file").ifBlank { str("file_path").ifBlank { str("path") } },
                    startLine = int("start_line", int("line", 1)),
                    endLine = int("end_line", int("start_line", int("line", 1))),
                    demoted = bool("demoted"),
                )
            }
        } catch (_: Throwable) {
            // Never stack-trace dialog; return empty.
            emptyList()
        }
    }

    companion object {
        fun getInstance(project: Project): OpenFoxService = project.getService(OpenFoxService::class.java)
    }
}
