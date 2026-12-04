#pragma once

#include <string>

namespace cluster::modmount
{
	bool mount(const std::wstring& modPath);
	bool mounted();
}
