#pragma once
// Plugins that keep themselves up to date (plugins.openpipeclub.com). One pair of files for all of them, compiled into each
// DLL and into MOD Loader.exe. Cluster has its own repository and therefore a copy (Cluster/build.ps1 refreshes it).
#include <string>

namespace selfupdate
{
	// At the very start, before the plugin opens its data files: finishes an update that is still waiting, then looks for a
	// new one in the background (unless the player switched that off). log is only called on this thread and in end().
	void begin(void (*log)(const char* line));
	// At the very end, when the plugin's files are closed again: swaps the files of a downloaded update.
	void end();

	bool enabled();
	void setEnabled(bool on);
	void check(); // now, also when switched off
	bool busy();
	std::string text(); // state for the menu, a German sentence in UTF-8
}
