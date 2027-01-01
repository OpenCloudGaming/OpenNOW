package com.opencloudgaming.opennow

import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document

/**
 * One small file per library game, so emulation frontends can list GeForce NOW as a platform. The
 * file is named after the game and holds the ID of the store version to launch.
 */
internal object FrontendGameFiles {
    const val EXTENSION = ".gfn"
    private val UNSAFE_CHARACTERS = Regex("""[\\/:*?"<>|\p{Cntrl}]""")
    private val TRADEMARKS = Regex("[®™©]")
    private const val MAX_ID_LENGTH = 32

    /** File names with the ID each one holds. */
    fun filesFor(library: List<GameInfo>, defaultVariantIds: Map<String, String>): Map<String, String> {
        val games = library.mapNotNull { game ->
            val variants = launchableGameVariants(game.variants)
            val variant = variants.firstOrNull { it.id == defaultVariantIds[game.id] }
                ?: variants.firstOrNull { it.librarySelected == true && isOwnedGameVariant(it) }
                ?: variants.firstOrNull(::isOwnedGameVariant)
                ?: game.variants.getOrNull(game.selectedVariantIndex)
            val name = game.title.replace(TRADEMARKS, "").replace(UNSAFE_CHARACTERS, "_").trim(' ', '.')
            variant?.id?.takeIf { name.isNotEmpty() && it.isNotEmpty() && it.all(Char::isDigit) }?.let { name to it }
        }.distinctBy { (_, id) -> id }
        // Shared storage does not tell upper and lower case apart.
        val timesUsed = games.groupingBy { (name, _) -> name.lowercase() }.eachCount()
        val namesWithId = games.map { (name, id) -> "$name ($id)".lowercase() }.toSet()
        return games.associate { (name, id) ->
            val unique = timesUsed[name.lowercase()] == 1 && name.lowercase() !in namesWithId
            (if (unique) name else "$name ($id)") + EXTENSION to id
        }
    }

    /** Leaves the folder with exactly [files]. Folders and anything without [EXTENSION] are not touched. */
    fun sync(context: Context, folder: Uri, files: Map<String, String>) {
        val resolver = context.contentResolver
        val folderId = DocumentsContract.getTreeDocumentId(folder)
        val existing = mutableMapOf<String, Uri>()
        resolver.query(
            DocumentsContract.buildChildDocumentsUriUsingTree(folder, folderId),
            arrayOf(Document.COLUMN_DISPLAY_NAME, Document.COLUMN_DOCUMENT_ID, Document.COLUMN_MIME_TYPE),
            null, null, null,
        )?.use { cursor ->
            while (cursor.moveToNext()) {
                val name = cursor.getString(0)
                if (name.endsWith(EXTENSION) && cursor.getString(2) != Document.MIME_TYPE_DIR) {
                    existing[name] = DocumentsContract.buildDocumentUriUsingTree(folder, cursor.getString(1))
                }
            }
        }
        (existing - files.keys).values.forEach { DocumentsContract.deleteDocument(resolver, it) }
        for ((name, id) in files) {
            val current = existing[name]
            if (current != null && launchId(context, current) == id) continue
            val file = current ?: DocumentsContract.createDocument(
                resolver,
                DocumentsContract.buildDocumentUriUsingTree(folder, folderId),
                "application/octet-stream",
                name,
            )
            val output = file?.let { resolver.openOutputStream(it, "wt") } ?: error("Could not write $name")
            output.use { it.write(id.toByteArray()) }
        }
    }

    /** The ID inside a game file, or null when it is not one. */
    fun launchId(context: Context, file: Uri): String? = runCatching {
        context.contentResolver.openInputStream(file)?.bufferedReader()?.use { reader ->
            generateSequence { reader.read().takeIf { it >= 0 }?.toChar() }.take(MAX_ID_LENGTH + 1).joinToString("").trim()
        }
    }.getOrNull()?.takeIf { it.length in 1..MAX_ID_LENGTH && it.all(Char::isDigit) }
}
