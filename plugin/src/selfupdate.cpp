// How an update goes: the plugin asks with the SHA-256 of its own DLL (backend/app/routes_plugins.py, plugin_update), gets
// the list of files that differ in the newest version and downloads those, each packed as it lies in the ZIP. They wait in
// "<plugin>.update\neu" next to the DLL until the game ends. A loaded DLL cannot be overwritten or deleted, but it can be
// renamed on the same drive: the old one moves to "<plugin>.update\alt" and is deleted at the next start. Nothing in there
// ends in .dll, or the game could load it.
#include "selfupdate.h"

#include <windows.h>
#include <winhttp.h>
#include <bcrypt.h>

#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cwctype>
#include <mutex>
#include <vector>

#pragma comment(lib, "winhttp.lib")
#pragma comment(lib, "bcrypt.lib")

#ifndef SELFUPDATE_HOST // the test sets its own
#define SELFUPDATE_HOST L"api.openpipeclub.com"
#define SELFUPDATE_PORT INTERNET_DEFAULT_HTTPS_PORT
#define SELFUPDATE_FLAGS WINHTTP_FLAG_SECURE
#define SELFUPDATE_DELAY 15000 // the game is busy loading at first
#endif

namespace
{
	enum class Step { Off, Waiting, Checking, Loading, Current, Ready, Installed, Unknown, Failed };

	struct File
	{
		int number = 0;
		std::string sha, was; // was: "-" when the installed version didn't have it
		uint64_t size = 0, packed = 0;
		int method = 0;
		std::wstring path;
	};

	std::mutex g_lock; // state, and the moment an update becomes ready
	Step g_step = Step::Off;
	std::string g_version, g_error;
	int g_percent = 0;
	bool g_ending = false;
	std::atomic<bool> g_stop{ false }, g_working{ false };
	void (*g_log)(const char*) = nullptr;
	std::wstring g_file, g_folder, g_name; // own DLL or EXE, its folder with a trailing \, its name without the ending
	bool g_program = false;                // an EXE, not a plugin in the game

	// ── Helpers ─────────────────────────────────────────────────────────────────────────────────────────

	std::wstring wide(const std::string& s)
	{
		std::wstring out(static_cast<size_t>(MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0)), L'\0');
		MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), static_cast<int>(out.size()));
		return out;
	}

	std::string narrow(const std::wstring& s)
	{
		std::string out(static_cast<size_t>(WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0, nullptr, nullptr)), '\0');
		WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), static_cast<int>(out.size()), nullptr, nullptr);
		return out;
	}

	bool exists(const std::wstring& path) { return GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES; }

	void set(Step step, const std::string& error = {})
	{
		std::lock_guard<std::mutex> hold(g_lock);
		g_step = step;
		g_error = error;
	}

	class Sha256
	{
	public:
		Sha256()
		{
			if (BCryptOpenAlgorithmProvider(&algorithm_, BCRYPT_SHA256_ALGORITHM, nullptr, 0) < 0) return;
			ok_ = BCryptCreateHash(algorithm_, &hash_, nullptr, 0, nullptr, 0, 0) >= 0;
		}
		~Sha256()
		{
			if (hash_) BCryptDestroyHash(hash_);
			if (algorithm_) BCryptCloseAlgorithmProvider(algorithm_, 0);
		}
		Sha256(const Sha256&) = delete;
		Sha256& operator=(const Sha256&) = delete;
		void add(const void* data, size_t size)
		{
			ok_ = ok_ && BCryptHashData(hash_, static_cast<PUCHAR>(const_cast<void*>(data)), static_cast<ULONG>(size), 0) >= 0;
		}
		std::string hex() // empty when something went wrong, which no expected hash equals
		{
			unsigned char raw[32];
			if (!ok_ || BCryptFinishHash(hash_, raw, sizeof raw, 0) < 0) return {};
			std::string out;
			for (const unsigned char b : raw) {
				out += "0123456789abcdef"[b >> 4];
				out += "0123456789abcdef"[b & 15];
			}
			return out;
		}
	private:
		BCRYPT_ALG_HANDLE algorithm_ = nullptr;
		BCRYPT_HASH_HANDLE hash_ = nullptr;
		bool ok_ = false;
	};

	std::string hashOf(const std::wstring& path)
	{
		const HANDLE file = CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING, FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
		if (file == INVALID_HANDLE_VALUE) return {};
		Sha256 sha;
		std::vector<char> part(1 << 18);
		DWORD got = 0;
		BOOL ok = FALSE;
		while ((ok = ReadFile(file, part.data(), static_cast<DWORD>(part.size()), &got, nullptr)) != FALSE && got) sha.add(part.data(), got);
		CloseHandle(file);
		return ok ? sha.hex() : std::string();
	}

	void removeTree(const std::wstring& folder)
	{
		WIN32_FIND_DATAW entry;
		const HANDLE find = FindFirstFileW((folder + L"\\*").c_str(), &entry);
		if (find == INVALID_HANDLE_VALUE) return;
		do {
			const std::wstring name = entry.cFileName;
			if (name == L"." || name == L"..") continue;
			if (!(entry.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY)) DeleteFileW((folder + L"\\" + name).c_str());
			else if (!(entry.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) removeTree(folder + L"\\" + name);
		} while (FindNextFileW(find, &entry));
		FindClose(find);
		RemoveDirectoryW(folder.c_str());
	}

	std::wstring store() { return g_folder + g_name + L".update"; }
	std::wstring readyFile() { return store() + L"\\bereit.txt"; }

	// Only one at a time per folder: MOD Loader.exe can run next to the plugin in the game
	class Turn
	{
	public:
		Turn()
		{
			uint64_t h = 14695981039346656037ull;
			for (const wchar_t c : store()) h = (h ^ static_cast<uint64_t>(towlower(c))) * 1099511628211ull;
			wchar_t name[64];
			swprintf_s(name, L"Local\\OPC-Update-%016llx", h);
			mutex_ = CreateMutexW(nullptr, FALSE, name);
			const DWORD got = mutex_ ? WaitForSingleObject(mutex_, 0) : WAIT_FAILED;
			mine_ = got == WAIT_OBJECT_0 || got == WAIT_ABANDONED;
		}
		~Turn()
		{
			if (mine_) ReleaseMutex(mutex_);
			if (mutex_) CloseHandle(mutex_);
		}
		Turn(const Turn&) = delete;
		Turn& operator=(const Turn&) = delete;
		explicit operator bool() const { return mine_; }
	private:
		HANDLE mutex_ = nullptr;
		bool mine_ = false;
	};

	std::vector<std::string> split(const std::string& line, size_t fields) // the last field keeps its spaces
	{
		std::vector<std::string> out;
		size_t at = 0;
		while (out.size() + 1 < fields) {
			const size_t end = line.find(' ', at);
			if (end == std::string::npos) return {};
			out.push_back(line.substr(at, end - at));
			at = end + 1;
		}
		out.push_back(line.substr(at));
		return out;
	}

	std::vector<std::string> lines(const std::string& text)
	{
		std::vector<std::string> out;
		for (size_t at = 0; at < text.size();) {
			size_t end = text.find('\n', at);
			if (end == std::string::npos) end = text.size();
			if (end > at) out.push_back(text.substr(at, end - at));
			at = end + 1;
		}
		return out;
	}

	bool isHash(const std::string& s) { return s.size() == 64 && s.find_first_not_of("0123456789abcdef") == std::string::npos; }

	// Stays below the plugin's folder, whatever the list says
	bool harmless(const std::string& path)
	{
		if (path.empty() || path.size() > 240 || path.find_first_of("\\:*?\"<>|") != std::string::npos) return false;
		for (size_t at = 0; at <= path.size();) {
			size_t end = path.find('/', at);
			if (end == std::string::npos) end = path.size();
			const std::string part = path.substr(at, end - at);
			if (part.empty() || part == "." || part == "..") return false;
			at = end + 1;
		}
		return true;
	}

	std::wstring local(const std::string& path)
	{
		std::wstring out = wide(path);
		for (wchar_t& c : out) if (c == L'/') c = L'\\';
		return out;
	}

	// ── Swapping the files ──────────────────────────────────────────────────────────────────────────────

	bool readText(const std::wstring& path, std::string& out)
	{
		FILE* f = _wfsopen(path.c_str(), L"rb", _SH_DENYNO);
		if (!f) return false;
		char part[4096];
		for (size_t got; (got = std::fread(part, 1, sizeof part, f)) != 0;) out.append(part, got);
		std::fclose(f);
		return true;
	}

	// bereit.txt: "<version>", "<SHA-256 of the DLL or EXE that loaded it> <its name>", then "<SHA-256> <path>" per file
	bool install(std::string& version, std::string& problem)
	{
		std::string text;
		if (!readText(readyFile(), text)) return false;
		const std::vector<std::string> all = lines(text);
		const std::vector<std::string> from = all.size() > 2 ? split(all[1], 2) : std::vector<std::string>();
		// Somebody put another version there in the meantime: that one stays
		if (from.empty() || !harmless(from[1]) || hashOf(g_folder + local(from[1])) != from[0]) {
			removeTree(store());
			return false;
		}
		version = all[0];
		struct Move { std::wstring now, target, old; bool had; };
		std::vector<Move> moves;
		for (size_t i = 2; i < all.size(); ++i) {
			const std::vector<std::string> f = split(all[i], 2);
			const std::wstring staged = f.empty() ? std::wstring() : store() + L"\\neu\\" + wide(f[0]);
			if (f.empty() || !isHash(f[0]) || !harmless(f[1]) || hashOf(staged) != f[0]) {
				removeTree(store()); // damaged, it is loaded again
				return false;
			}
			const std::wstring target = g_folder + local(f[1]);
			moves.push_back({ staged, target, store() + L"\\alt\\" + std::to_wstring(i) + L".alt", exists(target) });
		}
		CreateDirectoryW((store() + L"\\alt").c_str(), nullptr);
		size_t done = 0;
		DWORD error = 0;
		for (; done < moves.size(); ++done) {
			const Move& m = moves[done];
			for (size_t at = g_folder.size(); (at = m.target.find(L'\\', at)) != std::wstring::npos; ++at) CreateDirectoryW(m.target.substr(0, at).c_str(), nullptr);
			if (m.had && !MoveFileExW(m.target.c_str(), m.old.c_str(), MOVEFILE_REPLACE_EXISTING)) {
				error = GetLastError();
				break;
			}
			if (!MoveFileExW(m.now.c_str(), m.target.c_str(), 0)) {
				error = GetLastError();
				if (m.had) MoveFileExW(m.old.c_str(), m.target.c_str(), 0);
				break;
			}
		}
		if (done < moves.size()) { // all or nothing: back to the old version, the next start tries again
			problem = "Datei " + narrow(moves[done].target.substr(g_folder.size())) + " ist gesperrt (Fehler " + std::to_string(error) + ")";
			while (done--) {
				MoveFileExW(moves[done].target.c_str(), moves[done].now.c_str(), 0);
				if (moves[done].had) MoveFileExW(moves[done].old.c_str(), moves[done].target.c_str(), 0);
			}
			return false;
		}
		DeleteFileW(readyFile().c_str());
		removeTree(store() + L"\\neu");
		return true;
	}

	// ── Network ─────────────────────────────────────────────────────────────────────────────────────────

	class Net
	{
	public:
		Net()
		{
			session_ = WinHttpOpen(L"OPC Plugin Update", WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, nullptr, nullptr, 0);
			if (session_) WinHttpSetTimeouts(session_, 8000, 8000, 10000, 20000);
			host_ = session_ ? WinHttpConnect(session_, SELFUPDATE_HOST, SELFUPDATE_PORT, 0) : nullptr;
		}
		~Net()
		{
			if (host_) WinHttpCloseHandle(host_);
			if (session_) WinHttpCloseHandle(session_);
		}
		Net(const Net&) = delete;
		Net& operator=(const Net&) = delete;
		// sink gets the answer piece by piece and can stop it
		template <class Sink> bool get(const std::wstring& path, Sink sink)
		{
			const HINTERNET ask = host_ ? WinHttpOpenRequest(host_, L"GET", path.c_str(), nullptr, nullptr, nullptr, SELFUPDATE_FLAGS) : nullptr;
			if (!ask) return false;
			DWORD status = 0, size = sizeof status;
			bool ok = WinHttpSendRequest(ask, nullptr, 0, nullptr, 0, 0, 0) && WinHttpReceiveResponse(ask, nullptr)
				&& WinHttpQueryHeaders(ask, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, nullptr, &status, &size, nullptr) && status == 200;
			std::vector<char> part(1 << 16);
			while (ok) {
				DWORD got = 0;
				ok = !g_stop && WinHttpReadData(ask, part.data(), static_cast<DWORD>(part.size()), &got);
				if (!ok || !got) break;
				ok = sink(part.data(), static_cast<size_t>(got));
			}
			WinHttpCloseHandle(ask);
			return ok;
		}
	private:
		HINTERNET session_ = nullptr, host_ = nullptr;
	};

	// ── Unpacking (RFC 1951) ────────────────────────────────────────────────────────────────────────────

	class Inflate
	{
	public:
		Inflate(const std::vector<unsigned char>& in, std::vector<unsigned char>& out, size_t size) : in_(in), out_(out), size_(size) { out_.reserve(size); }
		bool run()
		{
			bool last = false;
			while (!last) {
				last = bits(1) != 0;
				const int kind = bits(2);
				if (bad_) return false;
				if (kind == 0 ? !stored() : kind == 1 ? !fixed() : kind == 2 ? !dynamic() : true) return false;
			}
			return !bad_ && out_.size() == size_;
		}
	private:
		struct Table { uint16_t count[16]{}, symbol[288]{}; };

		int bits(int n)
		{
			while (have_ < n) {
				if (at_ >= in_.size()) {
					bad_ = true;
					return 0;
				}
				hold_ |= static_cast<uint32_t>(in_[at_++]) << have_;
				have_ += 8;
			}
			const int v = static_cast<int>(hold_ & ((1u << n) - 1));
			hold_ >>= n;
			have_ -= n;
			return v;
		}
		static bool build(Table& t, const uint8_t* length, int n)
		{
			t = {};
			for (int i = 0; i < n; ++i) ++t.count[length[i]];
			t.count[0] = 0;
			int left = 1;
			for (int l = 1; l < 16; ++l) if ((left = left * 2 - t.count[l]) < 0) return false;
			uint16_t start[16]{};
			for (int l = 1; l < 15; ++l) start[l + 1] = static_cast<uint16_t>(start[l] + t.count[l]);
			for (int i = 0; i < n; ++i) if (length[i]) t.symbol[start[length[i]]++] = static_cast<uint16_t>(i);
			return true;
		}
		int symbol(const Table& t)
		{
			int code = 0, first = 0, index = 0;
			for (int l = 1; l < 16; ++l) {
				code |= bits(1);
				if (bad_) return -1;
				if (code - t.count[l] < first) return t.symbol[index + (code - first)];
				index += t.count[l];
				first = (first + t.count[l]) << 1;
				code <<= 1;
			}
			return -1;
		}
		bool stored()
		{
			hold_ = 0;
			have_ = 0;
			if (at_ + 4 > in_.size()) return false;
			const size_t n = in_[at_] | in_[at_ + 1] << 8, check = in_[at_ + 2] | in_[at_ + 3] << 8;
			at_ += 4;
			if (n != (~check & 0xffff) || at_ + n > in_.size() || out_.size() + n > size_) return false;
			out_.insert(out_.end(), in_.begin() + static_cast<ptrdiff_t>(at_), in_.begin() + static_cast<ptrdiff_t>(at_ + n));
			at_ += n;
			return true;
		}
		bool codes(const Table& literal, const Table& distance)
		{
			static const uint16_t base[] = { 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258 };
			static const uint8_t extra[] = { 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0 };
			static const uint16_t far_[] = { 1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577 };
			static const uint8_t more[] = { 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13 };
			for (;;) {
				int s = symbol(literal);
				if (s < 0) return false;
				if (s == 256) return true;
				if (s < 256) {
					if (out_.size() >= size_) return false;
					out_.push_back(static_cast<unsigned char>(s));
					continue;
				}
				if ((s -= 257) >= 29) return false;
				const size_t n = static_cast<size_t>(base[s]) + bits(extra[s]);
				if ((s = symbol(distance)) < 0 || s >= 30) return false;
				const size_t back = static_cast<size_t>(far_[s]) + bits(more[s]);
				if (bad_ || back > out_.size() || out_.size() + n > size_) return false;
				for (size_t i = 0; i < n; ++i) out_.push_back(out_[out_.size() - back]);
			}
		}
		bool fixed()
		{
			uint8_t length[288];
			for (int i = 0; i < 288; ++i) length[i] = static_cast<uint8_t>(i < 144 ? 8 : i < 256 ? 9 : i < 280 ? 7 : 8);
			Table literal, distance;
			build(literal, length, 288);
			for (int i = 0; i < 30; ++i) length[i] = 5;
			build(distance, length, 30);
			return codes(literal, distance);
		}
		bool dynamic()
		{
			static const uint8_t order[] = { 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15 };
			const int nl = bits(5) + 257, nd = bits(5) + 1, nc = bits(4) + 4;
			if (bad_ || nl > 286 || nd > 30) return false;
			uint8_t length[320]{};
			for (int i = 0; i < nc; ++i) length[order[i]] = static_cast<uint8_t>(bits(3));
			Table literal, distance;
			if (bad_ || !build(literal, length, 19)) return false;
			uint8_t all[320]{};
			for (int i = 0; i < nl + nd;) {
				const int s = symbol(literal);
				if (s < 0) return false;
				if (s < 16) {
					all[i++] = static_cast<uint8_t>(s);
					continue;
				}
				if (s == 16 && !i) return false;
				const uint8_t value = s == 16 ? all[i - 1] : static_cast<uint8_t>(0);
				int n = s == 16 ? 3 + bits(2) : s == 17 ? 3 + bits(3) : 11 + bits(7);
				if (bad_ || i + n > nl + nd) return false;
				while (n--) all[i++] = value;
			}
			return all[256] && build(literal, all, nl) && build(distance, all + nl, nd) && codes(literal, distance);
		}

		const std::vector<unsigned char>& in_;
		std::vector<unsigned char>& out_;
		size_t size_, at_ = 0;
		uint32_t hold_ = 0;
		int have_ = 0;
		bool bad_ = false;
	};

	// ── Looking and loading ─────────────────────────────────────────────────────────────────────────────

	bool load(Net& net, const std::string& ticket, const File& f, const std::wstring& staged, uint64_t& loaded, uint64_t total)
	{
		const std::wstring part = staged + L".teil";
		const HANDLE out = CreateFileW(part.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
		if (out == INVALID_HANDLE_VALUE) return false;
		Sha256 sha;
		uint64_t written = 0;
		const auto write = [&](const void* data, size_t size) {
			DWORD done = 0;
			sha.add(data, size);
			written += size;
			return WriteFile(out, data, static_cast<DWORD>(size), &done, nullptr) && done == size;
		};
		std::vector<unsigned char> packed;
		uint64_t came = 0;
		const std::wstring url = L"/api/plugins/update/file?t=" + wide(ticket) + L"&n=" + std::to_wstring(f.number);
		bool ok = !f.packed || net.get(url, [&](const char* data, size_t size) {
			came += size;
			if (came > f.packed) return false;
			{
				std::lock_guard<std::mutex> hold(g_lock);
				g_percent = total ? static_cast<int>((loaded + came) * 100 / total) : 0;
			}
			if (f.method == 0) return write(data, size); // the big map files come unpacked and go straight to the disk
			packed.insert(packed.end(), data, data + size);
			return true;
		});
		ok = ok && came == f.packed;
		if (ok && f.method == 8) {
			std::vector<unsigned char> plain;
			ok = Inflate(packed, plain, static_cast<size_t>(f.size)).run() && write(plain.data(), plain.size());
		}
		ok = ok && FlushFileBuffers(out);
		CloseHandle(out);
		ok = ok && written == f.size && sha.hex() == f.sha && MoveFileExW(part.c_str(), staged.c_str(), MOVEFILE_REPLACE_EXISTING);
		if (!ok) DeleteFileW(part.c_str());
		loaded += f.packed;
		return ok;
	}

	// Leftovers of an attempt at another version
	void clean(const std::wstring& folder, const std::vector<File>& files)
	{
		WIN32_FIND_DATAW entry;
		const HANDLE find = FindFirstFileW((folder + L"\\*").c_str(), &entry);
		if (find == INVALID_HANDLE_VALUE) return;
		do {
			bool wanted = (entry.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
			for (const File& f : files) wanted = wanted || wide(f.sha) == entry.cFileName;
			if (!wanted) DeleteFileW((folder + L"\\" + entry.cFileName).c_str());
		} while (FindNextFileW(find, &entry));
		FindClose(find);
	}

	void look()
	{
		const Turn turn;
		if (!turn) return set(Step::Failed, "Ein anderes Programm lädt es gerade");
		set(Step::Checking);
		const std::string own = hashOf(g_file);
		if (own.empty()) return set(Step::Failed, "Die eigene Datei ist nicht lesbar");
		Net net;
		std::string answer;
		const bool ok = net.get(L"/api/plugins/update?have=" + wide(own), [&](const char* data, size_t size) {
			answer.append(data, size);
			return answer.size() < (4u << 20);
		});
		if (!ok) return set(Step::Failed, "Keine Verbindung zu plugins.openpipeclub.com");
		const std::vector<std::string> all = lines(answer);
		if (!all.empty() && all[0] == "current") return set(Step::Current);
		if (!all.empty() && all[0] == "unknown") return set(Step::Unknown);
		if (all.size() < 3 || all[0].rfind("version ", 0) != 0 || all[1].rfind("ticket ", 0) != 0) return set(Step::Failed, "Unerwartete Antwort");
		const std::string version = all[0].substr(8), ticket = all[1].substr(7);

		std::vector<File> files;
		uint64_t total = 0, loaded = 0;
		for (size_t i = 2; i < all.size(); ++i) {
			const std::vector<std::string> f = split(all[i], 8);
			if (f.empty() || f[0] != "file" || !isHash(f[2]) || !harmless(f[7])) return set(Step::Failed, "Unerwartete Antwort");
			File file;
			file.number = std::atoi(f[1].c_str());
			file.sha = f[2];
			file.was = f[3];
			file.size = std::strtoull(f[4].c_str(), nullptr, 10);
			file.method = std::atoi(f[5].c_str());
			file.packed = std::strtoull(f[6].c_str(), nullptr, 10);
			file.path = local(f[7]);
			if (file.size > (1ull << 30) || (file.method != 0 && file.method != 8)) return set(Step::Failed, "Unerwartete Antwort");
			// Only what the player has: "MOD Loader.exe" and data folders are optional
			const size_t sub = file.path.find(L'\\');
			if (!exists(g_folder + file.path.substr(0, sub))) continue;
			if (exists(g_folder + file.path)) {
				const std::string now = hashOf(g_folder + file.path);
				if (now == file.sha) continue;
				if (sub != std::wstring::npos && file.was != "-" && now != file.was) continue; // the player's own map data
			}
			total += file.packed;
			files.push_back(file);
		}
		if (files.empty()) return set(Step::Current);

		{
			std::lock_guard<std::mutex> hold(g_lock);
			g_version = version;
			g_percent = 0;
			g_step = Step::Loading;
		}
		const std::wstring folder = store() + L"\\neu";
		CreateDirectoryW(store().c_str(), nullptr);
		if (!CreateDirectoryW(folder.c_str(), nullptr) && GetLastError() != ERROR_ALREADY_EXISTS)
			return set(Step::Failed, "Im Ordner des Plugins fehlt das Schreibrecht");
		clean(folder, files);
		std::string ready = version + "\n" + own + " " + narrow(g_file.substr(g_folder.size())) + "\n";
		for (const File& f : files) {
			const std::wstring staged = folder + L"\\" + wide(f.sha);
			if (hashOf(staged) == f.sha) loaded += f.packed; // from an attempt that was cut short
			else if (!load(net, ticket, f, staged, loaded, total)) return set(Step::Failed, "Der Download brach ab");
			std::wstring slashed = f.path;
			for (wchar_t& c : slashed) if (c == L'\\') c = L'/';
			ready += f.sha + " " + narrow(slashed) + "\n";
		}
		// Everything is there: from here on it counts, unless the game is ending right now
		std::lock_guard<std::mutex> hold(g_lock);
		if (g_ending) return;
		const std::wstring half = readyFile() + L".teil";
		FILE* out = _wfsopen(half.c_str(), L"wb", _SH_DENYRW);
		const bool wrote = out && std::fwrite(ready.data(), 1, ready.size(), out) == ready.size() && std::fflush(out) == 0;
		if (out) std::fclose(out);
		if (wrote && MoveFileExW(half.c_str(), readyFile().c_str(), MOVEFILE_REPLACE_EXISTING)) g_step = Step::Ready;
		else {
			g_step = Step::Failed;
			g_error = "Im Ordner des Plugins fehlt das Schreibrecht";
		}
	}

	DWORD WINAPI worker(LPVOID delay)
	{
		SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
		for (ULONGLONG until = GetTickCount64() + reinterpret_cast<ULONG_PTR>(delay); GetTickCount64() < until && !g_stop;) Sleep(100);
		if (!g_stop) look();
		g_working = false;
		// The thread keeps the DLL loaded (start), so it has to let go of it itself
		HMODULE self = nullptr;
		GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, reinterpret_cast<LPCWSTR>(&worker), &self);
		FreeLibraryAndExitThread(self, 0);
	}

	void start(ULONG_PTR delay)
	{
		if (g_folder.empty() || g_working.exchange(true)) return;
		{
			std::lock_guard<std::mutex> hold(g_lock);
			if (g_step == Step::Ready || g_step == Step::Installed) {
				g_working = false;
				return;
			}
			g_step = delay ? Step::Waiting : Step::Checking;
		}
		HMODULE self = nullptr;
		GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, reinterpret_cast<LPCWSTR>(&worker), &self);
		const HANDLE thread = CreateThread(nullptr, 0, worker, reinterpret_cast<LPVOID>(delay), 0, nullptr);
		if (thread) CloseHandle(thread);
		else {
			FreeLibrary(self);
			g_working = false;
		}
	}

	const wchar_t* const kKey = L"Software\\Open Pipe Club\\Plugin-Updates";
}

namespace selfupdate
{
	void begin(void (*log)(const char*))
	{
		HMODULE self = nullptr;
		GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, reinterpret_cast<LPCWSTR>(&worker), &self);
		std::wstring path(32768, L'\0');
		path.resize(GetModuleFileNameW(self, path.data(), static_cast<DWORD>(path.size())));
		const size_t slash = path.rfind(L'\\'), dot = path.rfind(L'.');
		if (slash == std::wstring::npos || dot == std::wstring::npos || dot < slash) return;
		g_log = log;
		g_file = path;
		g_folder = path.substr(0, slash + 1);
		g_name = path.substr(slash + 1, dot - slash - 1);
		g_program = self == GetModuleHandleW(nullptr);
		g_stop = false;
		g_ending = false;
		set(Step::Off);

		if (exists(store()) && !g_working) {
			const Turn turn;
			if (turn) {
				std::string version, problem;
				if (install(version, problem)) {
					g_version = version;
					set(Step::Installed);
					if (g_log) g_log(("Update " + version + " installiert, gilt ab dem naechsten Start").c_str());
					return;
				}
				if (!problem.empty()) {
					g_version = version;
					set(Step::Ready);
					if (g_log) g_log(("Update " + version + " wartet noch: " + problem).c_str());
					return;
				}
				removeTree(store() + L"\\alt");
				RemoveDirectoryW(store().c_str()); // only when nothing half loaded is left in it
			}
		}
		if (enabled()) start(SELFUPDATE_DELAY);
	}

	void end()
	{
		g_stop = true;
		{
			std::lock_guard<std::mutex> hold(g_lock);
			g_ending = true;
			if (g_step != Step::Ready) return;
		}
		const Turn turn;
		if (!turn) return;
		std::string version, problem;
		if (install(version, problem)) {
			set(Step::Installed);
			if (g_log) g_log(("Update " + version + " installiert").c_str());
		} else if (!problem.empty() && g_log) g_log(("Update " + version + " nicht installiert: " + problem).c_str());
	}

	bool enabled()
	{
		DWORD off = 0, size = sizeof off;
		RegGetValueW(HKEY_CURRENT_USER, kKey, g_name.c_str(), RRF_RT_REG_DWORD, nullptr, &off, &size);
		return off != 1;
	}

	void setEnabled(bool on)
	{
		const DWORD off = on ? 0 : 1;
		RegSetKeyValueW(HKEY_CURRENT_USER, kKey, g_name.c_str(), REG_DWORD, &off, sizeof off);
		if (on) return check();
		std::lock_guard<std::mutex> hold(g_lock);
		if (g_step == Step::Waiting) g_stop = true;
	}

	void check()
	{
		if (g_working) return;
		g_stop = false;
		start(0);
	}

	bool busy() { return g_working; }

	std::string text()
	{
		std::lock_guard<std::mutex> hold(g_lock);
		switch (g_step) {
		case Step::Waiting: return g_stop ? "Automatische Updates sind aus." : "Sucht gleich nach Updates.";
		case Step::Checking: return "Sucht nach Updates.";
		case Step::Loading: return "Lädt Version " + g_version + ", " + std::to_string(g_percent) + " %.";
		case Step::Current: return "Du hast die neueste Version.";
		case Step::Ready: return "Version " + g_version + " ist geladen und wird " + (g_program ? "beim Schließen" : "beim Beenden des Spiels") + " installiert.";
		case Step::Installed: return "Version " + g_version + " ist installiert und gilt ab dem nächsten Start.";
		case Step::Unknown: return "Diese Datei kommt nicht von plugins.openpipeclub.com und aktualisiert sich nicht.";
		case Step::Failed: return "Kein Update möglich: " + g_error + ".";
		default: return "Automatische Updates sind aus.";
		}
	}
}
