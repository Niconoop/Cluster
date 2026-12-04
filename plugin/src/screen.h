#pragma once

#include <windows.h>

namespace cluster::screen
{
	bool init();
	void shutdown();
	HWND gameWindow();
}
