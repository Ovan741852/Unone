--!strict
-- What the page or the App around a game knows: the player's language, the device, the clock, what the site can do.
-- A page says it before the game begins, an App a few ticks later, a test or a run from the sources never.
export type Facts = {
	lang: string?, -- the language the page wants
	newly: boolean?, -- it was another one at the last visit
	device: ("pc" | "tablet" | "phone")?,
	now: number?, zone: number?, -- milliseconds since 1970, and minutes east of UTC
	calm: boolean?, -- the player asked for little motion
	can: {[string]: any}, -- what the site offers, in the game's own words
	host: string, -- whose channels carry what is said later: <host>.locale {lang}, <host>.clock {now, zone}, <host>.controls {keyboard}
}
type Host = {read input: {read getHostData: (string) -> any}}

-- In Game.start. What nobody has said yet is nil. `host`: the site or App that goes on talking, "page" without one.
local function start(api: Host, host: string?): Facts
	local told = api.input.getHostData("page")
	local facts: Facts = if type(told) == "table" then table.clone(told) else {} :: any
	facts.can = if type(facts.can) == "table" then facts.can else {}
	facts.host = host or "page"
	return facts
end

-- In every Game.update: what is new in this tick (nil in nearly all of them). The facts then know it too.
local function heard(api: Host, facts: Facts): {[string]: any}?
	local news: {[string]: any} = {}
	local function said(channel: string): {[string]: any}
		local told = api.input.getHostData(`{facts.host}.{channel}`)
		return if type(told) == "table" then told else {}
	end
	local locale, clock = said("locale"), said("clock")
	if type(locale.lang) == "string" and locale.lang ~= facts.lang then news.lang = locale.lang end
	if type(clock.now) == "number" and clock.now ~= facts.now then news.now, news.zone = clock.now, tonumber(clock.zone) end
	if facts.device ~= "pc" and said("controls").keyboard == true then news.device = "pc" end
	if next(news) == nil then return nil end
	for name, value in news do (facts :: any)[name] = value end
	return news
end

-- The language to speak: what the player chose in the game, until the page changes to another one. The second value says
-- whether it is the player's own. Both nil: nobody has said, so wait for the lang of heard().
local function wanted(chosen: any, facts: Facts): (string?, boolean?)
	if type(chosen) == "string" and not facts.newly then return chosen, true end
	if type(facts.lang) == "string" then return facts.lang, false end
	return nil, nil
end

return {start=start, heard=heard, wanted=wanted}
