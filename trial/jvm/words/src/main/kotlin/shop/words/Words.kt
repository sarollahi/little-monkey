package shop.words

fun count(text: String) = text.split(" ").count { it.isNotEmpty() }
