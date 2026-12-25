/** What the core says in `detail`, when the text of the code is not enough. */
export default {
  fileNotChosen: { title: "Choose the file again", action: "This request uses a file that was not chosen on this computer. Hostdeck only reads the ones you pick here." },
  scriptFailed: { title: "A script stopped the request", action: "Nothing was sent. Read the error in the console and fix the script." },
  noAddress: { title: "The request has no address", action: "Write the address and send again." },
  responseGone: { title: "The full content of this response is no longer in memory", action: "Send the request again to have it." },
  tooLarge: { title: "This is too large", action: "Use a smaller file or text." },
  nameEmpty: { title: "The name is empty", action: "Write a name and try again." },
  folderNotEmpty: { title: "The folder is not empty", action: "Choose a new or empty one. To use a folder that already has a collection, open it from the APIs page." },
  noRequests: { title: "There are no requests to run", action: "Choose at least one HTTP request." },
};
