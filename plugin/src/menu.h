#pragma once

#include <d3d11.h>
#include <dxgi.h>
#include <string>

namespace cluster::menu
{
	void setGameDir(const std::string& gameDirUtf8);
	void onPresent(IDXGISwapChain* swapChain, const DXGI_SWAP_CHAIN_DESC& desc, bool foreground);
	void shutdown();

	bool isOpen();
	bool isCapturing();
}
