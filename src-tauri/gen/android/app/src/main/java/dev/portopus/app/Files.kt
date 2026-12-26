package dev.portopus.app

import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import java.io.File
import java.io.FileNotFoundException
import java.util.UUID

/** Copies between the documents of the system and files of the app, which are what the core opens. */
object Files {
  private const val DIR = DocumentsContract.Document.MIME_TYPE_DIR
  /** A provider may answer with a folder inside itself. */
  private const val MAX_DEPTH = 32

  private fun passing(context: Context) = File(context.cacheDir, "passing")

  /** What was only passing through when the app ended. */
  fun clean(context: Context) {
    passing(context).deleteRecursively()
  }

  /** A folder of its own, so that the name of the file stays the same. */
  private fun place(context: Context, keep: Boolean): File {
    val base = if (keep) File(context.filesDir, "picked") else passing(context)
    return File(base, UUID.randomUUID().toString()).apply { mkdirs() }
  }

  fun outgoing(context: Context, name: String) = File(place(context, false), safe(name))

  /** The name comes from another app: it must not leave the folder. */
  fun safe(name: String?): String {
    val clean = (name ?: "").map { if (it == '/' || it == '\\' || it.isISOControl()) '_' else it }.joinToString("").trim()
    val short = if (clean.length > 120) clean.takeLast(120) else clean
    return if (short.isEmpty() || short == "." || short == "..") "file" else short
  }

  private fun nameOf(context: Context, uri: Uri): String? =
    context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
      if (it.moveToFirst()) it.getString(0) else null
    }

  fun bring(context: Context, uri: Uri, keep: Boolean): String {
    // Another app could point to a private file of this one.
    if (uri.scheme != "content" || uri.authority?.startsWith(context.packageName) == true) throw SecurityException("not a document")
    val target = File(place(context, keep), safe(nameOf(context, uri)))
    read(context, uri, target)
    return target.path
  }

  private fun read(context: Context, uri: Uri, target: File) {
    val input = context.contentResolver.openInputStream(uri) ?: throw FileNotFoundException(uri.toString())
    input.use { from -> target.outputStream().use { from.copyTo(it, 256 * 1024) } }
  }

  private class Item(val id: String, val name: String, val folder: Boolean)

  private fun list(context: Context, tree: Uri, id: String): List<Item> {
    val columns = arrayOf(
      DocumentsContract.Document.COLUMN_DOCUMENT_ID,
      DocumentsContract.Document.COLUMN_DISPLAY_NAME,
      DocumentsContract.Document.COLUMN_MIME_TYPE,
    )
    val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, id)
    val found = mutableListOf<Item>()
    context.contentResolver.query(children, columns, null, null, null)?.use {
      while (it.moveToNext()) found.add(Item(it.getString(0), safe(it.getString(1)), it.getString(2) == DIR))
    }
    return found
  }

  fun bringTree(context: Context, tree: Uri): String {
    val root = DocumentsContract.getTreeDocumentId(tree)
    val name = nameOf(context, DocumentsContract.buildDocumentUriUsingTree(tree, root))
    val target = File(place(context, false), safe(name))
    bringFolder(context, tree, root, target, 0)
    return target.path
  }

  private fun bringFolder(context: Context, tree: Uri, id: String, target: File, depth: Int) {
    if (depth > MAX_DEPTH) return
    target.mkdirs()
    for (item in list(context, tree, id)) {
      val file = File(target, item.name)
      if (item.folder) bringFolder(context, tree, item.id, file, depth + 1)
      else read(context, DocumentsContract.buildDocumentUriUsingTree(tree, item.id), file)
    }
  }

  fun send(context: Context, file: File, uri: Uri) {
    // "wt": the document may exist and be longer.
    val output = context.contentResolver.openOutputStream(uri, "wt") ?: throw FileNotFoundException(uri.toString())
    output.use { to -> file.inputStream().use { it.copyTo(to, 256 * 1024) } }
  }

  fun sendTree(context: Context, folder: File, tree: Uri) = sendFolder(context, folder, tree, DocumentsContract.getTreeDocumentId(tree))

  private fun sendFolder(context: Context, folder: File, tree: Uri, id: String) {
    val parent = DocumentsContract.buildDocumentUriUsingTree(tree, id)
    val existing = list(context, tree, id).associateBy { it.name }
    for (file in folder.listFiles().orEmpty().sortedBy { it.name }) {
      val same = existing[file.name]?.takeIf { it.folder == file.isDirectory }
      val type = if (file.isDirectory) DIR else "application/octet-stream"
      val uri = same?.let { DocumentsContract.buildDocumentUriUsingTree(tree, it.id) }
        ?: DocumentsContract.createDocument(context.contentResolver, parent, type, file.name)
        ?: throw FileNotFoundException(file.name)
      if (file.isDirectory) sendFolder(context, file, tree, DocumentsContract.getDocumentId(uri))
      else send(context, file, uri)
    }
  }

  fun forget(context: Context, uri: Uri) {
    DocumentsContract.deleteDocument(context.contentResolver, uri)
  }
}
