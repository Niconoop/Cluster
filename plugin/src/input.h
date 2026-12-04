#pragma once

#include <windows.h>

namespace cluster::input
{
	bool init();
	void shutdown();
	void onFrame(HWND gameWindow, bool foreground);

	// Verbraucht die seit dem letzten Frame aufgelaufenen Mausbewegungen (nur wenn das Menü Fokus hat).
	void consumeMenuMouse(LONG& dx, LONG& dy, LONG& wheel, bool& leftDown, bool& rightDown);
	void resetMenuMouse();
}
