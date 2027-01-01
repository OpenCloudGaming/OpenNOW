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

    /**
     * File names with the contents of each one. A game in [currentNames], by ID, keeps its file name
     * when its title changes, for example with the language, or when its default store does: frontends
     * match artwork by file name.
     */
    fun filesFor(
        library: List<GameInfo>,
        defaultVariantIds: Map<String, String>,
        currentNames: Map<String, String> = emptyMap(),
    ): Map<String, String> {
        val games = library.mapNotNull { game ->
            val variants = launchableGameVariants(game.variants)
            val variant = variants.firstOrNull { it.id == defaultVariantIds[game.id] }
                ?: variants.firstOrNull { it.librarySelected == true && isOwnedGameVariant(it) }
                ?: variants.firstOrNull(::isOwnedGameVariant)
                ?: game.variants.getOrNull(game.selectedVariantIndex)
            val name = game.title.replace(TRADEMARKS, "").replace(UNSAFE_CHARACTERS, "_").trim(' ', '.')
            val currentName = (listOfNotNull(variant) + game.variants).firstNotNullOfOrNull { currentNames[it.id] }
            variant?.takeIf { name.isNotEmpty() && it.id.isNotEmpty() && it.id.all(Char::isDigit) }?.let { Triple(name, it, currentName) }
        }.distinctBy { (_, variant) -> variant.id }
        // Shared storage does not tell upper and lower case apart.
        val taken = games.mapNotNull { (_, _, currentName) -> currentName?.lowercase() }.toMutableSet()
        return games.associate { (name, variant, currentName) ->
            val fileName = currentName
                ?: generateSequence(name) { "$it (${variant.id})" }.map { it + EXTENSION }.first { taken.add(it.lowercase()) }
            fileName to contentsFor(variant)
        }
    }

    private fun contentsFor(variant: GameVariant) = buildString {
        append("# OpenNOW game entry\n[gfn_id] ${variant.id}\n[store] ${variant.store}\n")
        if (variant.store == "STEAM" && variant.storeId != null) append("[steamappid] ${variant.storeId}\n")
    }

    /** Leaves one file per game in the folder. Folders and anything without [EXTENSION] are not touched. */
    fun sync(context: Context, folder: Uri, library: List<GameInfo>, defaultVariantIds: Map<String, String>) {
        val resolver = context.contentResolver
        val folderId = DocumentsContract.getTreeDocumentId(folder)
        val existing = mutableMapOf<String, Uri>()
        val listing = resolver.query(
            DocumentsContract.buildChildDocumentsUriUsingTree(folder, folderId),
            arrayOf(Document.COLUMN_DISPLAY_NAME, Document.COLUMN_DOCUMENT_ID, Document.COLUMN_MIME_TYPE),
            null, null, null,
        ) ?: error("Could not list the folder")
        listing.use { cursor ->
            while (cursor.moveToNext()) {
                val name = cursor.getString(0)
                if (name.endsWith(EXTENSION) && cursor.getString(2) != Document.MIME_TYPE_DIR) {
                    existing[name] = DocumentsContract.buildDocumentUriUsingTree(folder, cursor.getString(1))
                }
            }
        }
        val currentContents = existing.mapValues { (_, file) -> read(context, file) }
        // Of two files for the same game, the shorter name is the original and the other a copy.
        val currentNames = currentContents.entries.sortedByDescending { it.key.length }
            .mapNotNull { (name, contents) -> contents?.let(::idIn)?.let { it to name } }.toMap()
        val files = filesFor(library, defaultVariantIds, currentNames)
        (existing - files.keys).values.forEach { DocumentsContract.deleteDocument(resolver, it) }
        for ((name, contents) in files) {
            if (currentContents[name] == contents) continue
            val file = existing[name] ?: DocumentsContract.createDocument(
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
