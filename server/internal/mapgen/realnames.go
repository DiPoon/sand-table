package mapgen

import "strings"

// realNames are well-known real places, lower-cased: countries, capitals,
// large cities and historic regions. The namer never returns one. Today's
// syllables can spell about half of them (Boston, Milan, Dover); the rest stay
// listed in case the syllables change. A less known place can still come up
// by chance.
var realNames = func() map[string]bool {
	m := map[string]bool{}
	for _, n := range strings.Fields(`
aachen aarhus aberdeen abidjan abuja abyssinia acapulco accra adana adelaide afghanistan ajaccio alabama
alamein alaska albania alberta aleppo alexandria algeria algiers almaty alsace amiens amman amsterdam anatolia
ancona andalusia andorra angers angola ankara annam antalya antananarivo antioch antwerp anzio apia arabia
aragon arcadia archangel argentina arizona arkansas arles armenia arnhem arras ashgabat asmara assam astana
asturias asuncion athens atlanta attica auckland augsburg austin australia austria avignon azerbaijan babylon
bactria baghdad bahamas bahrain baku bali bamako banat bangkok bangladesh bangui banjul barbados barcelona
bardia bari basel basra bastia bastogne bataan batavia bath bavaria beijing beirut belarus belem belfast
belgium belgrade belize belmopan bengal benghazi benin bergamo bergen berlin bern bessarabia bhutan biafra
bielefeld bilbao birmingham bissau bizerte bogota bohemia bolivia bologna bolzano bombay bonn bordeaux borneo
bosnia boston botswana brasilia bratislava brazil brazzaville breda bremen brescia breslau brest brighton
brisbane bristol britain britannia brittany brno bruges brunei brussels bucharest budapest bujumbura bukhara
bulgaria burgas burgundy burma bursa burundi busan byblos caen cagliari cairo calabria calais calcutta
caledonia calgary california cambodia cambridge cameroon canada canberra cannes canterbury canton caracas
cardiff carolina carthage casablanca cassino castile catalonia catania celebes ceylon chad chengdu chennai
cherbourg chicago chile china chios chisinau chita chongqing chungking cilicia cluj coimbra colchis cologne
colombia colombo colorado comoros conakry congo constanta copenhagen cordoba corfu corinth cork cornwall
corsica courland crete crimea croatia cuba cyprus cyrenaica czechia dacia dakar dakota dalian dallas dalmatia
damascus danang danzig darfur darwin debrecen delaware delft delhi delphi denmark denver derna detroit dhaka
dijon dili djibouti dodoma doha dominica dortmund douala dover dresden dublin dubrovnik duisburg dundee
dunkirk durban durres dushanbe dusseldorf ecuador edinburgh egypt eindhoven emden england epirus erfurt
eritrea essen essex estonia eswatini ethiopia fez fiji finland fiume flanders flensburg florence florida
formosa france frankfurt freetown freiburg fukuoka funafuti gabon gaborone galatia galicia gallia galway
gambia gaul gaza gdansk geneva genoa georgetown georgia germania germany ghana ghent gitega glasgow gothenburg
granada graz greece grenada grenoble groningen guadalajara guadalcanal guam guangzhou guatemala guinea guyana
haarlem hague haifa haiphong haiti halifax halle hamburg hamilton hankow hanoi hanover harare harbin havana
hawaii heidelberg helsinki herat hesse hibernia hiroshima hispania hobart holland hollywood holstein homs
honduras honiara houston hungary iasi ibadan iberia iceland idaho illinois illyria incheon india indiana
indonesia ingria innsbruck inverness ionia iowa iran iraq ireland irkutsk islamabad israel istanbul italy
izmir jaffa jakarta jamaica japan java jena jerusalem johannesburg jordan juarez juba judea jutland kabul
kalinin kampala kandahar kano kansas karachi karelia karlsruhe kashmir kassel katanga kathmandu kaunas
kazakhstan kazan kent kentucky kenya khabarovsk kharkiv kharkov khartoum kiel kiev kigali kingston kinshasa
kiribati kobe koblenz kolkata konigsberg konya kordofan korea kosice kosovo krakow kurdistan kursk kuwait kyiv
kyoto labrador lagos lahore laon laos lapland latvia lausanne lebanon leeds leiden leipzig lemberg lemnos
leningrad leros lesbos lesotho leyte liberia libreville libya liechtenstein liege lille lilongwe lima limoges
lincoln linz lisbon lithuania liverpool livonia ljubljana lodz lombardy lome london lorraine louisiana lourdes
luanda lubeck lucca lusaka lusitania luxembourg luzon lviv lydia lyon maastricht macau macedonia madagascar
madras madrid magdeburg maine mainz majuro malaga malawi malaya malaysia maldives male mali malmedy malmo
malta managua manama manaus manchester manchukuo manchuria mandalay manila manitoba mannheim maputo marne
marrakesh marseille maryland maseru mauretania mauritania mauritius mbabane medan media melbourne memel
memphis mercia merida mesopotamia messina metz mexico miami michigan micronesia midway milan mindanao
minnesota minsk missouri modena mogadishu moldavia moldova mombasa monaco mongolia monrovia mons montana
montenegro monterrey montevideo montreal monza moravia morea morocco moroni moscow mostar mosul mozambique
mukden mumbai munich munster murcia murmansk muscat myanmar nagasaki nagoya nairobi namibia namur nancy
nanjing nanking nantes naples narvik nashville nassau natal nauru navarre naypyidaw nebraska nepal netherlands
nevada niamey nicaragua nice nicosia niger nigeria nimes nineveh normandy norway nouakchott novgorod nubia
numidia nuremberg odense odesa odessa ogaden ohio okinawa oklahoma oldenburg olympus oman omsk ontario oporto
oran oregon orel orlando orleans osaka oslo osnabruck ostend ostrava ottawa ottoman ouagadougou oxford padua
pakistan palau palembang palermo palestine palikir palmyra panama pannonia paraguay paramaribo paris parma
parthia passau patagonia patras peking penang persepolis persia perth peru petra petrograd philippines phoenix
phrygia pisa plovdiv plymouth podgorica podolia poitiers pola poland pomerania pompeii pontus portland porto
portsmouth portugal posen potsdam prague praia pretoria pristina provence prussia puebla punjab pyongyang
qatar qingdao quebec quito rabat rabaul ragusa rangoon ravenna recife regensburg reims rennes reykjavik rhodes
rhodesia riga rijeka rimini riyadh romania rome rosario roseau rostock rostov rotterdam rouen russia ruthenia
rwanda sahara saigon saipan sakhalin salerno salonika salvador salzburg samara samarkand samoa samos sanaa
santiago santos sapporo sarajevo saratov sardinia savoy saxony scandinavia schleswig scotland seattle sedan
sedona sendai senegal seoul serbia sevastopol seville seychelles shanghai sheffield shenyang siam siberia
sicily sidon siena silesia sinai singapore sinkiang skopje slovakia slovenia smolensk smyrna sofia sogdia
soissons somalia somaliland somme southampton spain sparta speyer split stalingrad stettin stirling stockholm
stralsund stuttgart sudan sudeten suez sumatra surabaya suriname sussex suva sweden switzerland sydney
syracuse syria szeged taipei taiwan tajikistan tallinn tampa tampere tangier tanzania taranto tarawa tartu
tashkent tbilisi tegucigalpa tehran tennessee texas thailand thebes thessaloniki thessaly thimphu thrace thule
thuringia tianjin tibet tientsin tijuana tilburg timbuktu timor tinian tirana tobago tobruk togo tokyo toledo
tomsk tonga tonkin toronto toulon toulouse tours transvaal transylvania trento treviso trier trieste trinidad
tripoli tripolitania trondheim troy tsingtao tula tunis tunisia turin turkey turkmenistan turku tuscany tuvalu
tver tyre tyrol udine uganda ukraine ulaanbaatar ulm ulster uppsala uruguay utah utrecht uzbekistan vaduz
valencia valletta valparaiso vancouver vanuatu varna vatican vegas venezuela venice veracruz verdun vermont
verona victoria vienna vientiane vietnam viipuri vilnius virginia vladivostok vlore volgograd volhynia vyborg
wales wallachia wallonia warsaw washington weimar wellington wessex westphalia windhoek windsor wisconsin
wismar worms wuhan wuppertal wyoming xian yangon yaounde yemen yerevan yokohama york ypres yugoslavia yukon
zadar zagreb zambia zanzibar zimbabwe zurich
`) {
		m[n] = true
	}
	return m
}()
