--!strict
local Page = require("../modules/page")
local told: {[string]: any} = {}
local api = {input={getHostData=function(channel: string): any return told[channel] end}}

local none = Page.start(api)
assert(none.lang==nil and none.device==nil and next(none.can)==nil and none.host=="page")
local lang, own = Page.wanted("ja", none)
assert(lang=="ja" and own==true,"the player's choice counts where nobody says anything")
lang, own = Page.wanted(nil, none)
assert(lang==nil and own==nil)

told.page = {lang="en",newly=false,device="phone",now=5,zone=480,calm=true,can={feedback=true}}
local facts = Page.start(api, "site")
assert(facts.device=="phone" and facts.calm and facts.can.feedback and facts.zone==480)
lang, own = Page.wanted("ja", facts)
assert(lang=="ja" and own==true)
lang, own = Page.wanted(nil, facts)
assert(lang=="en" and own==false)
facts.newly = true
lang, own = Page.wanted("ja", facts)
assert(lang=="en" and own==false,"the page changed since: the old choice is out of date")

told = {}
assert(Page.heard(api, facts)==nil)
told = {["site.locale"]={lang="ko"},["site.clock"]={now=7,zone=-60},["site.controls"]={keyboard=true}}
local news = assert(Page.heard(api, facts))
assert(news.lang=="ko" and news.now==7 and news.zone==-60 and news.device=="pc")
assert(facts.lang=="ko" and facts.now==7 and facts.device=="pc" and facts.calm,"the rest stays")
assert(Page.heard(api, facts)==nil,"said again, it is nothing new")
told = {["site.locale"]="broken",["site.clock"]={now="soon"},["other.locale"]={lang="fr"},["site.controls"]={keyboard=false}}
assert(Page.heard(api, facts)==nil and facts.lang=="ko")
print("page facts passed")
