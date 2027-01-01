package com.opencloudgaming.opennow

import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document

/**
 * One small file per library game, so emulation frontends can list GeForce NOW as a platform. The
 * file is named after the game. Inside, "#" starts a comment and every other line is "[key] value":
 * the GeForce NOW ID of the store version to launch, its store and, for Steam, the Steam app ID.
 */
internal object FrontendGameFiles {
    const val EXTENSION = ".gfn"
    private val UNSAFE_CHARACTERS = Regex("""[\\/:*?"<>|\p{Cntrl}]""")
    private val TRADEMARKS = Regex("[®™©]")
    private val GFN_ID = Regex("""^\[gfn_id\][ \t]*(\d{1,32})[ \t]*$""", RegexOption.MULTILINE)
    private val ONLY_ID = Regex("""\d{1,32}""")
    private const val MAX_FILE_LENGTH = 1024

    /** File names with the contents of each one. */
    fun filesFor(library: List<GameInfo>, defaultVariantIds: Map<String, String>): Map<String, String> {
        val games = library.mapNotNull { game ->
            val variants = launchableGameVariants(game.variants)
            val variant = variants.firstOrNull { it.id == defaultVariantIds[game.id] }
                ?: variants.firstOrNull { it.librarySelected == true && isOwnedGameVariant(it) }
                ?: variants.firstOrNull(::isOwnedGameVariant)
                ?: game.variants.getOrNull(game.selectedVariantIndex)
            val name = game.title.replace(TRADEMARKS, "").replace(UNSAFE_CHARACTERS, "_").trim(' ', '.')
            variant?.id?.takeIf { name.isNotEmpty() && it.isNotEmpty() && it.all(Char::isDigit) }?.let { name to variant }
        }.distinctBy { (_, variant) -> variant.id }
        // Shared storage does not tell upper and lower case apart.
        val timesUsed = games.groupingBy { (name, _) -> name.lowercase() }.eachCount()
        val namesWithId = games.map { (name, variant) -> "$name (${variant.id})".lowercase() }.toSet()
        return games.associate { (name, variant) ->
            val unique = timesUsed[name.lowercase()] == 1 && name.lowercase() !in namesWithId
            (if (unique) name else "$name (${variant.id})") + EXTENSION to contentsFor(variant)
        }
    }

    private fun contentsFor(variant: GameVariant) = buildString {
        append("# OpenNOW game entry\n[gfn_id] ${variant.id}\n[store] ${variant.store}\n")
        if (variant.store == "STEAM" && variant.storeId != null) append("[steamappid] ${variant.storeId}\n")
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
        for ((name, contents) in files) {
            val current = existing[name]
            if (current != null && read(context, current) == contents) continue
            val file = current ?: DocumentsContract.createDocument(
                resolver,
                DocumentsContract.buildDocumentUriUsingTree(folder, folderId),
                "application/octet-stream",
                name,
            )
            val output = file?.let { resolver.openOutputStream(it, "wt") } ?: error("Could not write $name")
            output.use { it.write(contents.toByteArray()) }
        }
    }

    /** The ID inside a game file, or null when it is not one. */
    fun launchId(context: Context, file: Uri): String? = read(context, file)?.let(::idIn)

    /** A file with just the ID also works, so one can be written by hand. */
    fun idIn(contents: String): String? =
        GFN_ID.find(contents)?.groupValues?.get(1) ?: contents.trim().takeIf(ONLY_ID::matches)

    private fun read(context: Context, file: Uri): String? = runCatching {
        context.contentResolver.openInputStream(file)?.bufferedReader()?.use { reader ->
            generateSequence { reader.read().takeIf { it >= 0 }?.toChar() }.take(MAX_FILE_LENGTH + 1).joinToString("")
        }
    }.getOrNull()?.takeIf { it.length <= MAX_FILE_LENGTH }
}
