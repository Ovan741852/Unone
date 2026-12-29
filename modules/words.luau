--!nonstrict
-- The words of a game in every language it speaks. The text in the source language is the key of all the others.
--
--   data://words/languages   {{code="zh-TW", name="中文", ...}, ...}: the languages in the order a switch goes round them,
--                            with whatever else the game keeps for each (fonts, units, the picture of its name)
--   data://words/<code>      a table {[source text]=text}, or lines of "source<tab>text" as bytes, with "\n" written out
--
-- Mark data://words/<code> on demand: only the language that is spoken is then fetched.
local Words: any = {source = "zh-TW", fallback = "en", lang = "zh-TW", tables = {}, missing = {}, order = {}, languages = {}, own = false}
local assets: any
local coming: string?, asked: string?

-- options: source (the language the game is written in), fallback (what somebody hears whose language is not there)
function Words.start(host: any, options: any)
	assets = host
	for k, v in options or {} do Words[k] = v end
	Words.lang = Words.source
	for i, l in assets.load("data://words/languages") do
		Words.order[i] = l.code
		Words.languages[l.code] = l
	end
end

-- The language for somebody. own: picked in the game before. browser: what the page or the App around the game speaks.
function Words.choose(own: any, browser: any): string
	local lang = if type(own) == "string" then own else browser
	if type(lang) ~= "string" then return Words.source end
	if Words.languages[lang] then return lang end
	local short = string.lower(string.match(lang, "^[^-_]+") or "")
	if Words.languages[short] then return short end
	for _, code in Words.order do
		if string.lower(string.match(code, "^[^-]+") :: string) == short then return code end
	end
	return Words.fallback
end

-- The file that has to come before a language can be spoken, or nil.
function Words.file(lang: string?): string?
	local code = lang or Words.lang
	if code == Words.source or Words.tables[code] or not Words.languages[code] then return nil end
	return "data://words/" .. code
end

local function lines(bytes: buffer): any
	local t = {}
	for _, line in string.split(buffer.tostring(bytes), "\n") do
		local p = string.split((string.gsub(line, "\r$", "")), "\t")
		if p[2] then t[(string.gsub(p[1], "\\n", "\n"))] = (string.gsub(p[2], "\\n", "\n")) end
	end
	return t
end
local function read(lang: string): any
	local id = Words.file(lang)
	local known, receipt = false, nil
	if id then known, receipt = pcall(assets.status, id) end
	if id and (not known or receipt.state == "ready") then
		local raw = assets.load(id)
		Words.tables[lang] = if type(raw) == "buffer" then lines(raw) else raw
	end
	return Words.tables[lang]
end

-- The language after the one that is spoken or on its way, for a switch.
function Words.next(): string
	return Words.order[(table.find(Words.order, coming or Words.lang) or 1) % #Words.order + 1]
end
-- Another language. The old one stays until the new words are there. own: the player picked it.
function Words.turn(lang: string, own: boolean?)
	coming, Words.own, asked = lang, own == true, nil
end
-- Call it once a tick. True in the tick in which the language changes: draw the page again.
function Words.step(): boolean
	local lang = coming
	if not lang then return false end
	local id = Words.file(lang)
	if id and not read(lang) then
		if asked ~= lang then
			asked = lang
			assets.request(id)
		end
		return false
	end
	coming, Words.lang = nil, lang
	return true
end

-- The text in the spoken language, with {0}, {1} ... filled in. What a language lacks is said in the source language and kept in Words.missing.
function Words.get(s: string, ...: any): string
	if Words.lang ~= Words.source then
		local t = Words.tables[Words.lang] or assets and read(Words.lang)
		local said = t and t[s]
		if said then
			s = said
		elseif t and string.find(s, "[\227-\237][\128-\191]") then
			Words.missing[s] = true
		end
	end
	if select("#", ...) == 0 then return s end
	local v = {...}
	return (string.gsub(s, "{(%d)}", function(i) return tostring(v[(tonumber(i) :: number) + 1]) end))
end
return Words
