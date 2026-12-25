//! Words that hold a sentence together in the languages people here are likely to write in. They say little about what
//! somebody looks for, and in a small index they look rare, so counting them does not tell.

use std::{collections::HashSet, sync::LazyLock};

/// In simple small letters, as [`crate::Folded`] writes them.
const COMMON: &str = "
a about after all also am an and any are as at be been before but by can could did do does for from get had has have
he her here him his how i if in into is it its just me much many my no not of on or our out over please she should so
some than that the their them then there these they this to up us was we were what when where which who whose why will
with would you your find show tell whats wheres
again against any because between both during each every everybody few here more most now off only other others own same
such too under very while yet

alle alt at av bare ble blei blir da de deg dei deira dem den denne der dere deres det dette di din disse ditt du eg ei
ein eit ej eller en enn er et etter for fordi fra fram ga gar ha hadde ham han hans har hennar hennes her hit hjem ho
hun hva hvem hver hvilken hvilke hvor hvordan hvorfor i ikke ikkje ingen inn jeg kan kom korleis kva kvar kven man mange
med meg mein mellom men mi min mitt mye na nar nei no noe noen nokon og ogsa om opp oss over pa sa sin sitt skal skulle
slik som til ut uten var vare ved vi vil ville vore vaere vaert vart

aer att av blir den det dig din ditt du efter eller en ett finns fran har hade han hon hur i inte jag kan med men mig
min mitt mycket nar nagon nagot och om pa sig sin som ska till under upp ut vad var vara vem vi vilken

af blev bliver efter en et findes fra hvad hvem hvornar hvor hvilken ikke jeg kan med meget mig nar nogen noget og om
op os sig som til ud var vaere

aber alle als am an auch auf aus bei bin bis bist da das dass dein dem den der des die dir doch du ein eine einem einen
einer er es fur hat habe haben hatte ich ihr im in ist ja kann kein mein mich mir mit nach nicht noch nur oder sich sie
sind so uber um und uns unser unsere viel von vor wann war warum was welche wenn wer wie wieviel wir wird wo zu zum zur

au aux avec ce ces cette combien comme comment dans de des du elle en est et etait il ils je la le les leur lui ma mais
me mes moi mon ne nos notre nous on ou par pas plus pour pourquoi quand que quel quelle qui sa se ses son sont sur ta
te tes toi ton tu un une vos votre vous

al como con cual cuando cuanto de del donde el ella ellos en entre era es esta este esto fue ha hay la las le lo los mas
me mi mis muy no nos nuestra nuestro para pero por porque que quien se si sin sobre son su sus te tiene tu un una y ya yo

che chi ci come con cosa cui da dal dei del della di dove e gli ho il io la le lei lo lui ma mi nel non per perche piu
quale quando quanto sono su suo ti tra un una uno vi

aan als bij dan dat de den die dit een en er haar heb heeft hem het hij hoe hoeveel ik in is je kan maar me met mij mijn
na naar niet nog of om onze ons ook op over te tot uit van veel voor waar waarom wanneer was wat we wel wie wij worden
wordt ze zijn zo zou

ale bo byc byl byla co czy dla do gdzie go i ich ile jak jaki je jego jest jestem juz kiedy kto ma mam mi moj moja na nie
o od po pod przez sa sie ta tak te tego ten to tu ty w we za z ze

ei en ette han hanen he ja jos joka jotka kanssa kuin kuka kun mika mina minun missa mita milloin mutta myos ne niin nyt
oli on ovat sen se sina tai tama vai
";

static WORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| COMMON.split_whitespace().collect());

/// They are all short.
const LONGEST: usize = 9;

pub fn is_common(word: &str) -> bool {
    word.len() <= LONGEST && WORDS.contains(word)
}

#[test]
fn none_is_longer() {
    assert_eq!(WORDS.iter().map(|word| word.len()).max(), Some(LONGEST));
}
